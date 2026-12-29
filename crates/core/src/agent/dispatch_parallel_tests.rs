//! 并行工具执行（Batch 4）回归测试。
//!
//! dispatch 三阶段改造（pre_admit → join_all 并发 → 按原顺序 finalize）
//! 需要覆盖的不变量：并发确证、非并行断批、session 消息顺序、取消传播；
//! 另加审批串行化（approval_lock）与"read_only 但不可并行"的保护。
//!
//! 并发确证不依赖计时断言：工具进入时递增 `started` 并维护 `max_started`
//! ——只有两个工具真的同时在跑，该值才会达到 2；串行执行下前一个必然
//! 先递减退出，`max_started` 恒为 1。

use super::*;
use crate::message::ToolCall;
use crate::provider::MockProvider;
use crate::tool::{Registry, Tool};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 探针工具共享态：事件序列 + 重叠计数。
#[derive(Default)]
struct ProbeShared {
    events: Mutex<Vec<String>>,
    started: AtomicI32,
    max_started: AtomicI32,
}

impl ProbeShared {
    fn log(&self) -> Vec<String> {
        self.events.lock().expect("events lock").clone()
    }
    fn max_started(&self) -> i32 {
        self.max_started.load(Ordering::SeqCst)
    }
}

/// 可配置探针工具：记录 start/end 事件与并发重叠度；`read_only` 可配
/// （并行分类独立于权限分类的既有保护仍由 probe() 保持 read_only=true），
/// `fail` 用于副作用 fail-fast（6.5）场景。
struct ProbeTool {
    name: &'static str,
    parallel: bool,
    read_only: bool,
    fail: bool,
    delay: Duration,
    shared: Arc<ProbeShared>,
}

fn probe(name: &'static str, parallel: bool, shared: Arc<ProbeShared>) -> Arc<ProbeTool> {
    Arc::new(ProbeTool {
        name,
        parallel,
        read_only: true,
        fail: false,
        delay: Duration::from_millis(60),
        shared,
    })
}

/// 只读但会失败的探针（验证只读失败不武装跳过）。
fn failing_probe(name: &'static str, parallel: bool, shared: Arc<ProbeShared>) -> Arc<ProbeTool> {
    Arc::new(ProbeTool {
        name,
        parallel,
        read_only: true,
        fail: true,
        delay: Duration::from_millis(60),
        shared,
    })
}

/// 副作用（read_only=false）探针：走串行路径，可配置执行失败。
fn write_probe(name: &'static str, shared: Arc<ProbeShared>, fail: bool) -> Arc<ProbeTool> {
    Arc::new(ProbeTool {
        name,
        parallel: false,
        read_only: false,
        fail,
        delay: Duration::from_millis(60),
        shared,
    })
}

#[async_trait::async_trait]
impl Tool for ProbeTool {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> &str {
        "probe tool for dispatch tests"
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object", "properties": {}})
    }
    // read_only 可配：probe() 恒为 true（保持“并行分类独立于权限分类”的
    // 既有验证语义），write_probe() 置 false 供副作用 fail-fast 测试。
    fn read_only(&self) -> bool {
        self.read_only
    }
    fn parallel_safe(&self) -> bool {
        self.parallel
    }
    async fn execute(&self, _args: serde_json::Value) -> Result<String> {
        self.shared
            .events
            .lock()
            .expect("events lock")
            .push(format!("{}-start", self.name));
        let now = self.shared.started.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.max_started.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(self.delay).await;
        self.shared.started.fetch_sub(1, Ordering::SeqCst);
        self.shared
            .events
            .lock()
            .expect("events lock")
            .push(format!("{}-end", self.name));
        if self.fail {
            return Err(CoreError::ToolError(format!("{} exploded", self.name)));
        }
        Ok(format!("{}:done", self.name))
    }
}

/// 记录并发进入数的审批 gate：max_active > 1 即出现并发审批。
struct CountingGate {
    active: AtomicI32,
    max_active: AtomicI32,
}

#[async_trait::async_trait]
impl PermissionGate for CountingGate {
    async fn check(
        &self,
        _tool_name: &str,
        _read_only: bool,
        _args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_active.fetch_max(now, Ordering::SeqCst);
        // 模拟交互审批等待：给并发违规留足暴露窗口。
        tokio::time::sleep(Duration::from_millis(60)).await;
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

fn agent_with_tools(tools: Vec<Arc<ProbeTool>>) -> Agent {
    let mut registry = Registry::new();
    for tool in tools {
        registry.register(tool);
    }
    let provider: Arc<dyn Provider> = Arc::new(MockProvider::new("mock", "mock-model"));
    let config = AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 1,
        system_prompt: String::new(),
        session_id: String::new(),
        max_subagent_depth: 0,
        context_window: 0,
        auto_mode: false,
        cache_warming: false,
        quota: Default::default(),
        guardian: Default::default(),
        verify: Default::default(),
    };
    let agent = Agent::new(provider, Arc::new(registry), config);
    // 测试直接调 handle_tool_calls（不经过 provider 请求构建），需要手动
    // 同步 stale-rejection 的版本基线，否则首个调用即被误判 stale。
    let version = agent.tool_registry.version();
    agent
        .captured_registry_version
        .store(version.0, Ordering::Relaxed);
    agent
}

fn tc(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: "{}".to_string(),
    }
}

fn tool_contents(agent: &Agent) -> Vec<String> {
    agent
        .session
        .messages()
        .iter()
        .filter(|m| m.role == crate::message::Role::Tool)
        .map(|m| m.content.clone())
        .collect()
}

#[tokio::test]
async fn consecutive_parallel_tools_execute_concurrently() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        probe("pa", true, shared.clone()),
        probe("pb", true, shared.clone()),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "pa"), tc("2", "pb")])
        .await
        .expect("parallel batch dispatch");

    // 并发确证：两个工具的执行窗口重叠。
    assert_eq!(shared.max_started(), 2, "parallel batch must overlap");
    assert_eq!(
        tool_contents(&agent),
        vec!["pa:done".to_string(), "pb:done".to_string()]
    );
    // pa 结束前 pb 已开始（join_all 同时推进两个 future）。
    let log = shared.log();
    let pa_end = log
        .iter()
        .position(|e| e == "pa-end")
        .expect("pa-end recorded");
    let pb_start = log
        .iter()
        .position(|e| e == "pb-start")
        .expect("pb-start recorded");
    assert!(
        pb_start < pa_end,
        "pb must start before pa ends under concurrent execution: {log:?}"
    );
}

#[tokio::test]
async fn non_parallel_tool_breaks_the_batch() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        probe("p1", true, shared.clone()),
        probe("sq", false, shared.clone()),
        probe("p2", true, shared.clone()),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "p1"), tc("2", "sq"), tc("3", "p2")])
        .await
        .expect("mixed batch dispatch");

    // 非并行调用断批：三个调用各自完整执行，无任何重叠。
    assert_eq!(shared.max_started(), 1, "mixed batch must not overlap");
    assert_eq!(
        shared.log(),
        vec!["p1-start", "p1-end", "sq-start", "sq-end", "p2-start", "p2-end"]
    );
    assert_eq!(
        tool_contents(&agent),
        vec![
            "p1:done".to_string(),
            "sq:done".to_string(),
            "p2:done".to_string()
        ]
    );
}

/// `read_only=true` 但未 opt-in `parallel_safe` 的工具（ask_user 形态）必须
/// 保持串行——这是"并行分类独立于权限分类"的保护性断言。use_skill 曾列于
/// 此类，Batch 7.4 起纯读论证成立改为 opt-in（见 tool-builtin/use_skill.rs），
/// 其形态的批内行为由下方专属用例确证。
#[tokio::test]
async fn read_only_without_opt_in_stays_serialized() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        probe("ia", false, shared.clone()),
        probe("ib", false, shared.clone()),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "ia"), tc("2", "ib")])
        .await
        .expect("sequential dispatch");

    assert_eq!(shared.max_started(), 1, "non-opt-in tools must stay serial");
    assert_eq!(
        tool_contents(&agent),
        vec!["ia:done".to_string(), "ib:done".to_string()]
    );
}

// ── Batch 7.4：use_skill 形态 opt-in ──

/// use_skill 形态（read_only=true + parallel_safe=true，分类与
/// tool-builtin/use_skill.rs 一致，本体单测另钉分类）与 read_file 形态同批：
/// 并发确证（max_started==2，串行恒为 1）+ finalize 严格按调用原序落账。
/// skill-acl 尾注的提取写点在 dispatch finalize（Phase C 顺序执行），不属
/// Tool trait，探针不复现；本用例钉的是批内并发与原序语义。
#[tokio::test]
async fn use_skill_shape_runs_concurrently_with_read_file() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        probe("use_skill", true, shared.clone()),
        probe("read_file", true, shared.clone()),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "use_skill"), tc("2", "read_file")])
        .await
        .expect("use_skill + read_file parallel batch");

    assert_eq!(
        shared.max_started(),
        2,
        "use_skill shape must overlap with read_file"
    );
    assert_eq!(
        tool_contents(&agent),
        vec!["use_skill:done".to_string(), "read_file:done".to_string()]
    );
}

#[tokio::test]
async fn cancel_mid_batch_aborts_with_cancelled_error() {
    let shared = Arc::new(ProbeShared::default());
    let mut slow_a = probe("pa", true, shared.clone());
    let mut slow_b = probe("pb", true, shared.clone());
    Arc::get_mut(&mut slow_a).expect("sole owner").delay = Duration::from_millis(300);
    Arc::get_mut(&mut slow_b).expect("sole owner").delay = Duration::from_millis(300);
    let mut agent = agent_with_tools(vec![slow_a, slow_b]);
    let token = agent.cancel_token();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        token.cancel();
    });
    let res = agent
        .handle_tool_calls(&[tc("1", "pa"), tc("2", "pb")])
        .await;
    assert!(
        matches!(res, Err(CoreError::Cancelled)),
        "mid-batch cancellation must surface Err(Cancelled), got {res:?}"
    );
    // 取消不是工具失败：不得落账任何 Tool 消息。
    assert!(
        tool_contents(&agent).is_empty(),
        "cancelled batch must not persist tool messages"
    );
}

/// 并行批次在 ask 模式下会并发触发多个 gate.check；approval_lock 必须把
/// 交互审批串行化（max_active 恒为 1）。工具本身的执行仍并发。
#[tokio::test]
async fn approval_prompts_serialize_under_parallel_batch() {
    let gate = Arc::new(CountingGate {
        active: AtomicI32::new(0),
        max_active: AtomicI32::new(0),
    });
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        probe("pa", true, shared.clone()),
        probe("pb", true, shared.clone()),
    ];
    let mut agent = agent_with_tools(tools).with_permission_gate(gate.clone());
    agent
        .handle_tool_calls(&[tc("1", "pa"), tc("2", "pb")])
        .await
        .expect("gated parallel batch");
    assert_eq!(
        gate.max_active.load(Ordering::SeqCst),
        1,
        "approval prompts must never overlap"
    );
    assert_eq!(
        tool_contents(&agent),
        vec!["pa:done".to_string(), "pb:done".to_string()]
    );
}

/// 批次大小为 1 时回落单发串行路径（行为等价的冒烟验证）。
#[tokio::test]
async fn single_parallel_tool_runs_via_sequential_path() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![probe("solo", true, shared.clone())];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "solo")])
        .await
        .expect("single dispatch");
    assert_eq!(tool_contents(&agent), vec!["solo:done".to_string()]);
}

// ── 副作用 fail-fast（Batch 6.5，串行路径）──

/// 记录调用但恒拒绝的 gate：模拟用户逐次拒绝。
struct DenyGate;

#[async_trait::async_trait]
impl PermissionGate for DenyGate {
    async fn check(
        &self,
        _tool_name: &str,
        _read_only: bool,
        _args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        Err("denied by test gate".to_string())
    }
}

#[tokio::test]
async fn side_effect_failure_skips_later_side_effects_but_keeps_reads() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        write_probe("w1", shared.clone(), true),
        probe("r1", true, shared.clone()),
        write_probe("w2", shared.clone(), false),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "w1"), tc("2", "r1"), tc("3", "w2")])
        .await
        .expect("mixed dispatch");

    let log = shared.log();
    assert!(
        log.contains(&"w1-start".to_string()) && log.contains(&"w1-end".to_string()),
        "failing tool must actually execute: {log:?}"
    );
    assert!(
        log.contains(&"r1-start".to_string()),
        "read-only call must still run after a side-effect failure"
    );
    assert!(
        !log.iter().any(|e| e.starts_with("w2-")),
        "w2 must not execute after w1 failed: {log:?}"
    );

    let contents = tool_contents(&agent);
    assert_eq!(contents.len(), 3, "w1 error + r1 result + w2 skip note");
    assert!(contents[0].starts_with("Tool error:"), "{}", contents[0]);
    assert_eq!(contents[1], "r1:done");
    assert!(
        contents[2].contains("skipped") && contents[2].contains("w1"),
        "w2 must carry a skip note naming the failed tool: {}",
        contents[2]
    );
}

#[tokio::test]
async fn read_only_failure_does_not_arm_skip() {
    let shared = Arc::new(ProbeShared::default());
    let tools = vec![
        failing_probe("r1", true, shared.clone()),
        write_probe("w2", shared.clone(), false),
    ];
    let mut agent = agent_with_tools(tools);
    agent
        .handle_tool_calls(&[tc("1", "r1"), tc("2", "w2")])
        .await
        .expect("dispatch");
    assert!(
        shared.log().contains(&"w2-start".to_string()),
        "a read-only failure must not skip later side effects"
    );
    assert!(!tool_contents(&agent).iter().any(|c| c.contains("skipped")));
}

#[tokio::test]
async fn pre_execution_denial_does_not_arm_skip() {
    // 权限拒绝发生在执行前、未改状态：w1 被拒后 w2 仍要拿到自己的裁决
    // 机会（用户可能放行第二个），不得被跳过。
    let shared = Arc::new(ProbeShared::default());
    let mut agent = agent_with_tools(vec![
        write_probe("w1", shared.clone(), false),
        write_probe("w2", shared.clone(), false),
    ])
    .with_permission_gate(Arc::new(DenyGate));
    agent
        .handle_tool_calls(&[tc("1", "w1"), tc("2", "w2")])
        .await
        .expect("dispatch");
    let contents = tool_contents(&agent);
    assert_eq!(contents.len(), 2, "both calls attempted, none skipped");
    assert!(contents[0].contains("Permission denied"), "{}", contents[0]);
    assert!(
        contents[1].contains("Permission denied"),
        "w2 must be attempted (own gate decision), not skipped: {}",
        contents[1]
    );
    assert!(!contents.iter().any(|c| c.contains("skipped")));
}

#[tokio::test]
async fn skip_armed_state_does_not_leak_across_turns() {
    let shared = Arc::new(ProbeShared::default());
    let mut agent = agent_with_tools(vec![
        write_probe("w1", shared.clone(), true),
        write_probe("w2", shared.clone(), false),
        write_probe("w3", shared.clone(), false),
    ]);
    agent
        .handle_tool_calls(&[tc("1", "w1"), tc("2", "w2")])
        .await
        .expect("turn 1");
    agent
        .handle_tool_calls(&[tc("3", "w3")])
        .await
        .expect("turn 2");
    assert!(
        shared.log().contains(&"w3-start".to_string()),
        "skip state is per-handle_tool_calls and must not leak into the next turn"
    );
}
