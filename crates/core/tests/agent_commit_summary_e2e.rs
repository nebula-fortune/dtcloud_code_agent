//! End-to-end: `Agent::run()` → auto-commit subject taken from the model's
//! assistant text (the gap closed by `f6f81c2`).
//!
//! The unit tests in `git_workflow::tests` prove `summarize_from` + `commit_auto`
//! honour a passed summary. This test proves the *wiring*: that `Agent::execute_tool`
//! actually pulls the assistant message from the live session and feeds it to
//! `commit_auto`, so a real agent run produces a human-readable commit subject
//! instead of the mechanical `write_file: <path>` fallback.
//!
//! We drive `Agent::run` with a `ScriptedProvider` (replays a fixed sequence of
//! assistant text + tool_calls across stream() calls) and an inline write tool,
//! against a fresh isolated git repo. No real model, no network.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dtcloud_code_core::agent::{Agent, AgentConfig};
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::git_workflow::GitWorkflow;
use dtcloud_code_core::message::ToolCall;
use dtcloud_code_core::provider::{Chunk, Provider, Request};
use dtcloud_code_core::tool::{Registry, Tool};

/// A provider that replays a scripted sequence of `(assistant_text, tool_calls)`
/// per `stream()` call. Each call pops the front script; when only one remains
/// it is reused (so the final "no tool_calls" turn can terminate the run loop).
struct ScriptedProvider {
    name: String,
    model: String,
    scripts: Mutex<Vec<(String, Vec<ToolCall>)>>,
}

impl ScriptedProvider {
    fn new(scripts: Vec<(String, Vec<ToolCall>)>) -> Self {
        assert!(!scripts.is_empty(), "need at least one script");
        Self {
            name: "scripted".into(),
            model: "test-model".into(),
            scripts: Mutex::new(scripts),
        }
    }
}

#[async_trait]
impl Provider for ScriptedProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn model(&self) -> &str {
        &self.model
    }
    async fn stream(
        &self,
        _request: Request,
        _cancel: tokio_util::sync::CancellationToken,
    ) -> std::result::Result<tokio::sync::mpsc::Receiver<Result<Chunk>>, CoreError> {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let (text, tool_calls) = {
            let mut s = self.scripts.lock().unwrap();
            if s.len() > 1 {
                s.remove(0)
            } else {
                s[0].clone()
            }
        };
        tokio::spawn(async move {
            if !text.is_empty() {
                let _ = tx.send(Ok(Chunk::TextDelta(text))).await;
            }
            for tc in tool_calls {
                let _ = tx.send(Ok(Chunk::ToolCall(tc))).await;
            }
            let _ = tx
                .send(Ok(Chunk::Usage {
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    cached_tokens: 0,
                }))
                .await;
        });
        Ok(rx)
    }
}

/// Minimal inline write tool — writes `path`/`content` to disk. Name is
/// `write_file` so the agent's `extract_write_paths` (which keys on `path`)
/// picks up the target and hands it to `commit_auto`. No sandbox of its own;
/// the test agent runs with `sandbox = None` so checks are no-ops.
struct WriteFile;

#[async_trait]
impl Tool for WriteFile {
    fn name(&self) -> &str {
        "write_file"
    }
    fn description(&self) -> &str {
        "write a file"
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "content": {"type": "string"}
            },
            "required": ["path", "content"]
        })
    }
    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CoreError::ToolError("missing 'path'".into()))?;
        let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
        std::fs::write(path, content).map_err(|e| CoreError::ToolError(e.to_string()))?;
        Ok(format!("wrote {path}"))
    }
}

/// Fresh isolated repo under temp. RAII cleanup.
struct Scratch {
    dir: std::path::PathBuf,
}
impl Scratch {
    fn new() -> Self {
        // 唯一性必须靠计数器：Windows 的 SystemTime 粒度约 15ms，两个并行
        // 测试同刻启动会拿到相同 nanos → 同一临时目录 → git 仓库互相污染。
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("agent-e2e-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn agent_commit_subject_taken_from_model_text() {
    // E2E proof of the wiring closed by f6f81c2.
    let scratch = Scratch::new();
    let target = scratch.dir.join("hello.txt");

    let wf = Arc::new(GitWorkflow::open(&scratch.dir));
    let mut registry = Registry::new();
    registry.register(Arc::new(WriteFile));

    // Two-turn script:
    //   turn 1 — model narrates + calls write_file
    //   turn 2 — model concludes with bare text (no tool_calls → run loop ends)
    let agent = Agent::new(
        Arc::new(ScriptedProvider::new(vec![
            (
                "Create hello.txt with a greeting. The rest is detail.".into(),
                vec![ToolCall {
                    id: "call_1".into(),
                    name: "write_file".into(),
                    arguments: serde_json::json!({
                        "path": target.to_string_lossy(),
                        "content": "hi"
                    })
                    .to_string(),
                }],
            ),
            ("Done.".into(), vec![]),
        ])),
        Arc::new(registry),
        // Empty session_id: skip SQLite persistence (test isolation — no
        // writes to ~/.dtcloud-code/sessions.db). The git-centric commit path
        // does not depend on persistence.
        AgentConfig {
            bg_concurrency: 4,
            allow_nested_bg: false,
            max_steps: 5,
            system_prompt: "test".into(),
            session_id: String::new(),
            max_subagent_depth: 1,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: Default::default(),
            guardian: Default::default(),
            verify: Default::default(),
        },
    );
    let mut agent = agent.with_git_workflow(wf.clone());

    agent
        .run("please do it")
        .await
        .expect("agent.run should complete");

    // Exactly one auto-commit must exist, and its subject must be the FIRST
    // SENTENCE of the model's assistant text — proving the wiring pulls the
    // session's assistant message and feeds it through summarize_from().
    let log = wf.log(5);
    assert_eq!(
        log.len(),
        1,
        "expected exactly one auto-commit, got {log:?}"
    );
    assert_eq!(
        log[0].subject, "Create hello.txt with a greeting.",
        "commit subject must be the model's first sentence, not the fallback"
    );
    // Negative guard: the mechanical fallback would start with the tool name.
    assert!(
        !log[0].subject.starts_with("write_file:"),
        "subject fell back to mechanical template: {}",
        log[0].subject
    );
    // And the file actually landed (proves the tool really ran).
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "hi");
}

#[tokio::test]
async fn agent_commit_falls_back_when_model_gives_no_prose() {
    // Counter-test: when the assistant turn that precedes the tool_call has NO
    // usable text, commit_auto must fall back to the `write_file: <path>`
    // template. This pins the None/empty branch of the wiring.
    let scratch = Scratch::new();
    let target = scratch.dir.join("silent.txt");

    let wf = Arc::new(GitWorkflow::open(&scratch.dir));
    let mut registry = Registry::new();
    registry.register(Arc::new(WriteFile));

    let agent = Agent::new(
        Arc::new(ScriptedProvider::new(vec![
            // Turn 1: assistant text is EMPTY (some models emit only a tool_call
            // with no accompanying prose). summarize_from("") == "" → fallback.
            (
                String::new(),
                vec![ToolCall {
                    id: "call_1".into(),
                    name: "write_file".into(),
                    arguments: serde_json::json!({
                        "path": target.to_string_lossy(),
                        "content": "x"
                    })
                    .to_string(),
                }],
            ),
            ("ok".into(), vec![]),
        ])),
        Arc::new(registry),
        AgentConfig {
            bg_concurrency: 4,
            allow_nested_bg: false,
            max_steps: 5,
            system_prompt: "test".into(),
            session_id: String::new(),
            max_subagent_depth: 1,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: Default::default(),
            guardian: Default::default(),
            verify: Default::default(),
        },
    );
    let mut agent = agent.with_git_workflow(wf.clone());

    agent.run("go").await.expect("run should complete");

    let log = wf.log(5);
    assert_eq!(log.len(), 1);
    assert!(
        log[0].subject.starts_with("write_file:"),
        "expected mechanical fallback subject, got: {}",
        log[0].subject
    );
}
