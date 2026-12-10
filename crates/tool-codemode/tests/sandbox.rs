//! 集成测试：QuickJS 沙箱的**隔离边界**与端到端超时。
//!
//! 内联测试（`src/lib.rs` / `src/engine.rs`）已覆盖桥接调用、permission gate、
//! 目录预算、输出 cap。这里补的是三类**安全边界**——它们是这个 crate 存在的
//! 理由，却恰恰没有测试守着：
//!
//! 1. 宿主全局不可达：脚本拿不到 `require` / `process` / `fetch` 等逃逸面，
//!    也拿不到 `globalThis.process`；
//! 2. 每次执行是独立作用域：上一次脚本挂在 `globalThis` 上的东西，下一次
//!    看不到（每次一个新 `Runtime`，不是复用）；
//! 3. 超时在**工具层**端到端生效：runaway 脚本被中断并报出可辨的错误，
//!    而不是把调用线程永久挂住。

use dtcloud_code_config::CodemodeConfig;
use dtcloud_code_core::tool::{Registry, Tool};
use dtcloud_code_tool_codemode::CodeModeTool;
use serde_json::json;
use std::sync::Arc;

/// 最小只读工具：白名单里必须至少有一个工具，`CodeModeTool::build` 才会返回
/// `Some`（空白名单 = codemode 不启用）。
struct ProbeTool;

#[async_trait::async_trait]
impl Tool for ProbeTool {
    fn name(&self) -> &str {
        "probe"
    }

    fn description(&self) -> &str {
        "returns a fixed payload; test-only"
    }

    fn schema(&self) -> serde_json::Value {
        json!({ "type": "object", "properties": {} })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, _args: serde_json::Value) -> dtcloud_code_core::error::Result<String> {
        Ok("payload".to_string())
    }
}

fn build_codemode() -> Arc<dyn Tool> {
    let mut registry = Registry::new();
    registry.register(Arc::new(ProbeTool));
    let config = CodemodeConfig {
        enabled: true,
        tools: vec!["probe".to_string()],
        ..CodemodeConfig::default()
    };
    let (tool, _handle) =
        CodeModeTool::build(&registry, &config).expect("非空白名单必须构建出 codemode 工具");
    tool
}

/// 沙箱里不存在宿主逃逸面。
///
/// 只断言 `undefined`——若某个全局被意外注入（例如将来为图方便挂了 `process`），
/// 这条会立刻变红，这正是它的价值。
#[tokio::test]
async fn host_globals_are_not_reachable() {
    let tool = build_codemode();
    // 注意：`typeof eval("process")` 挡不住 eval 自身抛 ReferenceError——必须
    // 用 try/catch 包住，否则脚本整体 reject，测的就不是「不可达」而是「抛错」。
    let script = r#"
        const safe = (fn) => { try { return fn(); } catch (e) { return "threw"; } };
        const names = ["require", "process", "fetch", "XMLHttpRequest", "module",
                       "exports", "__dirname", "__filename", "Deno", "Bun"];
        const probe = names.map((name) => name + "=" + (typeof globalThis[name]));
        // 间接取值（eval / new Function）同样不能绕过：沙箱是空全局作用域。
        // 注意这里取的是**返回值**（"undefined" 这个字符串），不是它的 typeof。
        probe.push("viaEvalProcess=" + safe(() => eval("typeof process")));
        probe.push("viaEvalRequire=" + safe(() => eval("typeof require")));
        probe.push("viaFunctionProcess=" + safe(() => new Function("return typeof process")()));
        probe.push("viaFunctionRequire=" + safe(() => new Function("return typeof require")()));
        return probe.join(",");
    "#;
    let out = tool
        .execute(json!({ "code": script }))
        .await
        .expect("脚本本身应正常执行");

    for line in out.split(',') {
        let (name, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("无法解析探针输出片段: {line:?}（整体输出: {out}）"));
        let value = value.trim();
        match name {
            // 间接取值：正常应得 "undefined"；若 eval/Function 本身被禁用而
            // 抛错（"threw"）是更强的防护，同样可接受——但绝不能是 object/function。
            "viaEvalProcess" | "viaEvalRequire" | "viaFunctionProcess" | "viaFunctionRequire" => {
                assert!(
                    value == "undefined" || value == "threw",
                    "{name} 应不可达（返回 undefined 或被禁而抛错），实际为 {value:?}"
                )
            }
            _ => assert_eq!(
                value, "undefined",
                "{name} 在沙箱里应为 undefined，实际为 {value:?}——宿主逃逸面被暴露了"
            ),
        }
    }
}

/// 每次执行拿到全新作用域：上一次挂在 globalThis 上的值不可见。
///
/// 这条守的是「不复用 Runtime」这个设计——一旦有人为性能把 Runtime 缓存起来，
/// 跨脚本的状态泄漏（以及跨会话的数据串味）会立刻被这个测试拦下。
#[tokio::test]
async fn each_execution_gets_a_fresh_global_scope() {
    let tool = build_codemode();

    let first = tool
        .execute(json!({ "code": "globalThis.leaked = 'A'; return 'set';" }))
        .await
        .expect("第一次执行应成功");
    assert_eq!(first, "set");

    let second = tool
        .execute(json!({ "code": "return typeof globalThis.leaked;" }))
        .await
        .expect("第二次执行应成功");
    assert_eq!(
        second, "undefined",
        "上一次执行设置的全局值泄漏到了下一次（Runtime 被复用？）"
    );
}

/// 超时在工具层端到端生效：runaway 脚本被中断，错误可辨识。
#[tokio::test]
async fn timeout_interrupts_runaway_script_end_to_end() {
    let tool = build_codemode();
    let err = tool
        .execute(json!({
            "code": "while (true) {}",
            "timeout_ms": 150,
        }))
        .await
        .expect_err("无限循环必须被超时中断，而不是挂住调用方");

    let message = err.to_string();
    assert!(
        message.contains("codemode"),
        "超时错误应带 codemode 前缀便于归因，实际: {message}"
    );
}
