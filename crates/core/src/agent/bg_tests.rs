//! 15.2b 后台子代理执行的行为测试（D-01 §6 测试计划）。

use super::*;
use crate::provider::{Chunk, MockProvider, Provider, Request};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// 流永不主动关闭的 provider：后台子代理保持 Running 直到被取消。
struct HungProvider;

#[async_trait::async_trait]
impl Provider for HungProvider {
    fn name(&self) -> &str {
        "hung"
    }
    fn model(&self) -> &str {
        "hung-model"
    }
    async fn stream(
        &self,
        _request: Request,
        cancel: CancellationToken,
    ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        tokio::spawn(async move {
            cancel.cancelled().await;
            drop(tx);
        });
        Ok(rx)
    }
}

fn bg_agent(hung: bool, bg_concurrency: u32) -> Agent {
    // hung 标志控制的是**子代理**的 provider（subagent capability 注入的那个）——
    // 父 provider 在本测试里不被消费。
    let provider: Arc<dyn Provider> = Arc::new(MockProvider::new("mock", "mock-model"));
    let child_provider: Arc<dyn Provider> = if hung {
        Arc::new(HungProvider)
    } else {
        Arc::new(MockProvider::new("mock", "mock-model"))
    };
    let config = AgentConfig {
        bg_concurrency,
        allow_nested_bg: false,
        max_steps: 1,
        system_prompt: String::new(),
        session_id: String::new(),
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
        cache_warming: false,
        quota: Default::default(),
        guardian: Default::default(),
        verify: Default::default(),
    };
    Agent::new(provider, Arc::new(Registry::new()), config)
        .with_subagent_capability(child_provider, Arc::new(Registry::new()))
}

/// 等待注册表条目进入终态（最多 5s）。
async fn wait_terminal(agent: &Agent, id: &str) -> crate::agent::bg_children::BgChildStatus {
    for _ in 0..100 {
        if let Ok(reg) = agent.bg_children.lock() {
            if let Some(child) = reg.get(id) {
                if child.status != crate::agent::bg_children::BgChildStatus::Running {
                    return child.status.clone();
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("background child did not reach a terminal state within 5s: {id}");
}

/// `bg:true` 立即返回跟踪 id，不阻塞等待子代理完成（D-01 §1：进程内后台）。
#[tokio::test]
async fn bg_returns_tracking_id_immediately() {
    let agent = bg_agent(false, 4);
    let started = std::time::Instant::now();
    let res = agent
        .execute_subagent_inner(&serde_json::json!({"task": "do work", "bg": true}), &[])
        .await
        .expect("bg spawn must succeed");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "bg spawn must return immediately, took {:?}",
        started.elapsed()
    );
    assert!(res.contains("background task"), "got: {res}");
    assert!(res.contains("started (in-process"), "got: {res}");
    // 收尾：取消子代理并等待收敛，避免测试泄漏运行任务。
    agent.shutdown_bg_children().await;
}

/// 完成的子代理把真实回复（provenance 包裹）与 usage 回填注册表。
#[tokio::test]
async fn bg_child_completes_and_records_result() {
    let agent = bg_agent(false, 4);
    let res = agent
        .execute_subagent_inner(&serde_json::json!({"task": "do work", "bg": true}), &[])
        .await
        .expect("spawn");
    let id = res
        .split("background task ")
        .nth(1)
        .and_then(|s| s.split(' ').next())
        .expect("tracking id in result")
        .to_string();
    let status = wait_terminal(&agent, &id).await;
    assert_eq!(
        status,
        crate::agent::bg_children::BgChildStatus::Done,
        "MockProvider 子代理应正常完成"
    );
    let reg = agent.bg_children.lock().unwrap();
    let child = reg.get(&id).unwrap();
    let result = child.result.as_deref().expect("result recorded");
    assert!(result.contains("provenance=untrusted"), "got: {result}");
    assert!(result.contains("subagent output"), "got: {result}");
}

/// 父取消联动：父 cancel token 触发后 Running 子代理转 Cancelled。
#[tokio::test]
async fn parent_cancel_cancels_running_child() {
    let agent = bg_agent(true, 4);
    let res = agent
        .execute_subagent_inner(&serde_json::json!({"task": "hang", "bg": true}), &[])
        .await
        .expect("spawn");
    let id = res
        .split("background task ")
        .nth(1)
        .and_then(|s| s.split(' ').next())
        .expect("tracking id")
        .to_string();
    agent.cancel();
    let status = wait_terminal(&agent, &id).await;
    assert_eq!(
        status,
        crate::agent::bg_children::BgChildStatus::Cancelled,
        "父取消必须联动子代理"
    );
    agent.shutdown_bg_children().await;
}

/// 并发上限：cap=1 时第二个后台 spawn 被拒；cap=0 = 禁用（D-01 §4）。
#[tokio::test]
async fn bg_concurrency_cap_and_disable() {
    let agent = bg_agent(true, 1);
    let first = agent
        .execute_subagent_inner(&serde_json::json!({"task": "a", "bg": true}), &[])
        .await
        .expect("first spawn ok");
    let second = agent
        .execute_subagent_inner(&serde_json::json!({"task": "b", "bg": true}), &[])
        .await;
    assert!(
        second
            .as_ref()
            .unwrap_err()
            .to_string()
            .contains("concurrency cap"),
        "second spawn must hit the cap: {second:?}"
    );
    let _ = first;

    let disabled = bg_agent(true, 0);
    let res = disabled
        .execute_subagent_inner(&serde_json::json!({"task": "a", "bg": true}), &[])
        .await;
    assert!(
        res.as_ref()
            .unwrap_err()
            .to_string()
            .contains("background disabled"),
        "cap=0 must disable background: {res:?}"
    );
    agent.shutdown_bg_children().await;
}

/// 嵌套后台默认禁止：is_bg_child 的 Agent 再 spawn bg 被拒（D-01 §4 扇出深度 1）。
#[tokio::test]
async fn nested_bg_forbidden_by_default() {
    let mut agent = bg_agent(false, 4);
    agent.is_bg_child = true;
    let res = agent
        .execute_subagent_inner(&serde_json::json!({"task": "nested", "bg": true}), &[])
        .await;
    assert!(
        res.as_ref()
            .unwrap_err()
            .to_string()
            .contains("nested background"),
        "nested bg must be rejected by default: {res:?}"
    );
    // 显式开启后放行（allow_nested_bg）。
    let mut allowed = bg_agent(false, 4);
    allowed.is_bg_child = true;
    allowed.config.allow_nested_bg = true;
    let res = allowed
        .execute_subagent_inner(&serde_json::json!({"task": "nested", "bg": true}), &[])
        .await;
    assert!(res.is_ok(), "allow_nested_bg=true must permit: {res:?}");
    allowed.shutdown_bg_children().await;
    agent.shutdown_bg_children().await;
}

/// cross_process bg 的发布物料：file_json 是 v2 payload（nonce 齐全）。
#[tokio::test]
async fn cross_process_bg_plan_is_v2_payload() {
    let agent = bg_agent(false, 4);
    let plan = agent
        .prepare_cross_process_task("explore", "survey code", None)
        .expect("plan");
    assert!(!plan.nonce.is_empty(), "nonce must be generated");
    let file: serde_json::Value = serde_json::from_str(&plan.file_json).expect("valid json");
    let parsed =
        crate::task_payload::parse_task_payload(&file, "fallback").expect("v2 payload parses");
    assert_eq!(parsed.payload.task, "survey code");
    assert_eq!(parsed.payload.agent.role, "explore");
    assert_eq!(parsed.payload.nonce, plan.nonce);
    // 文件落在受控队列目录（cfg(test) 为临时目录）。
    assert!(plan.task_path.ends_with(format!("{}.json", plan.task_id)));
}
