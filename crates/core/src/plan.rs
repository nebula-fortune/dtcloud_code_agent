//! `/plan` — Plan/Build dual-agent (对标 OpenCode Plan/Build dual primary agents).
//!
//! OpenCode 把 agent 分成两个 primary 实例:`plan`(read-only + 只能写 `.opencode/plans/*.md`
//! + `plan_exit` 工具问用户切到 build)和 `build`(全权限 + `plan_enter` 工具)。本仓的
//!   `/mode plan` 只切 ReadOnly sandbox,**不**落盘 plan、**不**问切换、**不**拒子代理执行。
//!   本档把 plan mode 从"切 ReadOnly sandbox"升级为真双主代理对标档A(轻量):
//!
//! - plan 落盘到 `.dtcloud-code/plans/<task>.md`(对标 `.opencode/plans/`,项目级)
//! - `plan_exit` 工具问用户切 build,确认后下轮 user input 自动切 build mode
//! - plan mode 下拒子代理执行(对标 OpenCode `task.general: deny`)
//!
//! 不做档B 重型(真双 agent 实例独立 session/permission/sandbox 各轴 + per-agent
//!   Ruleset 热切换完整化,24-32h,本仓单终端 REPL 非多 Tab IDE 落地场景存疑,留后续)。
//!  档B 軅量已落地(本档后续补充):
//!
//! - `explore` 子代理在 plan mode 放行(对标 OpenCode plan-mode workflow Phase 1,
//!   forces the explore subagent to survey the codebase read-only),其余 role 仍拒
//!   对标 OpenCode `task.general: deny`。档A 全拒子代理过严,档B 放行 explore 解锁
//!   Phase 1 探查。落地:`FileSandbox::allow_subagent_role` trait + `Sandbox` override
//!   + `execute_subagent` 改拒条件。
//! - `plan_exit` 工具(`tool-builtin/src/plan_exit.rs`):对标 OpenCode `tool/plan.ts`,
//!   只读工具,agent 末调问用户切 build mode,复用 ask_user 的 render/resolve stdin 模式。
//!   档A 走 slash `/plan exit` 因 ReadOnly 下 agent 无法调写工具,但 plan_exit 是只读
//!   工具可调,档B 真工具化让 agent 主动问切而非等用户触发 slash。

use std::path::{Path, PathBuf};

/// plan 模式只读工具白名单（评审 C2②：单一事实源——桌面端本地 plan 路径
/// 与 serve `/api/mode` 的 plan preset 共用；不在名单内的工具对模型隐藏，
/// 而非依赖沙箱拒绝，避免模型反复尝试写操作）。
pub const PLAN_READ_ONLY_TOOLS: &[&str] = &[
    "read_file",
    "ls",
    "glob",
    "grep",
    "read_image",
    "list_symbols",
    "read_symbol",
    "find_references",
    "trace_callers",
    "trace_callees",
    "trace_chain",
    "blast_radius",
    "file_deps",
    "repo_map",
    "lsp_query",
    "web_search",
    "web_fetch",
];

/// 工具是否属于 plan 模式只读白名单。
pub fn plan_read_only_tool(name: &str) -> bool {
    PLAN_READ_ONLY_TOOLS.contains(&name)
}

/// 从全量注册表构建 plan 模式只读注册表：白名单外工具对模型隐藏。
pub fn build_read_only_registry(base: &crate::tool::Registry) -> crate::tool::Registry {
    let mut filtered = crate::tool::Registry::new();
    for tool in base.list() {
        if plan_read_only_tool(tool.name()) {
            filtered.register(std::sync::Arc::clone(tool));
        }
    }
    filtered
}

/// 「回复即计划」的 plan 提示词后缀。与 [`plan_prompt`]（TUI 落盘语义：
/// 用 write_file 写 `.dtcloud-code/plans/*.md` + plan_exit 工具）不同：
/// 本变体配只读注册表使用——write_file 对模型不可见，落盘工作流不可达；
/// 计划产物以最终回复文本交付。桌面端本地 plan 路径与 serve plan preset
/// 共用（Desktop Plan→Build 与 WebUI 同语义）。
pub const PLAN_REPLY_PROMPT_MARKER: &str = "# Plan Mode — Read-Only Planning (reply-as-plan)";

pub fn plan_reply_prompt() -> &'static str {
    concat!
    ("# Plan Mode — Read-Only Planning (reply-as-plan)\n",
     "当前轮次是严格只读规划：只能探查和分析，不能修改文件、执行命令、调用子代理或外部 MCP。\n",
     "最终回复必须是一份可直接审阅和执行的 Markdown 计划，包含目标、现状（探查到的关键文件/代码路径）、",
     "实施步骤（写明文件路径）和验证方法（如何端到端测试）。\n",
     "不要尝试落盘计划文件；上层会把最终回复保存为可审阅的 Plan → Build 交接产物。\n",
     "plan 要 concise 但够 execute：只写推荐方案，含要改的文件路径 + 验证步骤。")
}

/// 从叠加了 [`plan_reply_prompt`] 的提示词还原基础提示词（serve 侧
/// plan → build 切换用）；未叠加时原样返回。叠加方应以
/// `base + "\n\n" + plan_reply_prompt()` 拼接，本函数按起始标记截断。
#[must_use]
pub fn strip_plan_reply_prompt(prompt: &str) -> &str {
    match prompt.find(PLAN_REPLY_PROMPT_MARKER) {
        Some(idx) => prompt[..idx].trim_end(),
        None => prompt,
    }
}

/// The system prompt for the plan agent. 对标 OpenCode `session/prompt/plan-mode.txt` +
/// `plan.txt`,适配本仓 ReadOnly sandbox + `.dtcloud-code/plans/` 落盘路径。
///
/// Key adaptations from OpenCode:
/// -档B 軅量:plan mode 放行只读 `explore` 子代理对标 OpenCode Phase 1 (forces the
///   explore subagent to survey the codebase read-only),其余 role 仍拒对标 OpenCode
///   `task.general: deny`。档A 全拒子代理过严,档B 放行 explore 解锁 Phase 1 探查。
/// -档B 軅量:`plan_exit` 工具(`tool-builtin/src/plan_exit.rs`)对标 OpenCode `tool/plan.ts`,
///   只读工具 agent 末调问用户切 build mode。档A 走 slash `/plan exit` 因 ReadOnly 下 agent
///   无法调写工具,但 plan_exit 是只读工具可调,档B 真工具化让 agent 主动问切。
/// - 落盘路径 `.dtcloud-code/plans/<task>.md`(项目级,对标 `.opencode/plans/`).
pub fn plan_prompt() -> &'static str {
    "# Plan Mode — Read-Only Planning\n\n\
     你当前在 plan mode(只读规划阶段)。**严禁**任何文件修改、命令执行。\n\
     只能用 read-only 工具(read_file / ls / glob / grep / list_symbols / read_symbol /\n\
     find_references / trace_*)探查代码,理解用户请求,设计实现方案。\n\n\
     ## Plan 落盘\n\n\
     把你的最终 plan 写到 `.dtcloud-code/plans/<task>.md`(用 write_file 工具,该路径在\n\
     plan mode 下被沙箱特例允许写)。plan 文件格式:\n\n\
     ```markdown\n\
     # Plan: <task 一句话>\n\n\
     ## 目标\n<用户要什么>\n\n\
     ## 现状\n<探查到的关键文件/代码路径/现状>\n\n\
     ## 方案\n<分步骤的实现方案,含要改的文件路径>\n\n\
     ## 验证\n<如何端到端测试改动>\n\
     ```\n\n\
     ## 工作流\n\n\
     1. 探查:用 read-only 工具理解请求与代码;可 spawn `explore` 子代理并行探查\n\
     2. 澄清:如有歧义,直接在回复里问用户\n\
     3. 设计:写出实现方案\n\
     4. 落盘:把 plan 写到 `.dtcloud-code/plans/<task>.md`\n\
     5. 完成:调 `plan_exit` 工具问用户切到 build mode 开始执行(或告诉用户用 `/plan exit`)\n\n\
     ## 约束\n\n\
     - **绝不**修改任何文件(除了 `.dtcloud-code/plans/*.md`)\n\
     - **绝不**执行 bash 命令(ReadOnly sandbox 已拦)\n\
     - **绝不**spawn 非 explore 子代理(plan mode 下只放行只读 explore role,其余被拒)\n\
     - plan 要 concise 但够 execute:含要改的文件路径 + 验证步骤\n\
     - 不要在 plan 里写所有备选方案,只写推荐方案"
}

/// Build the plan file path for a task. 对标 OpenCode `Session.plan(info, instance)`
/// → `<data>/plans/<session>.md`,但本仓用项目级 `.dtcloud-code/plans/` 而非全局 data dir
/// (对标 OpenCode 的 `.opencode/plans/` 项目级路径,因 plan 与具体工作区绑定).
///
/// `task` 是用户给的任务描述(可能含空格/中文/标点);做 slugify 处理:
/// 取前 40 字符,把空格/标点替成 `-`,连续 `-` 折叠,首尾 `-` 裁掉,空回 `untitled`。
/// 时间戳后缀保唯一(对标 OpenCode plan 文件名含 session id 防覆盖).
///
/// 返回项目根下的 `.dtcloud-code/plans/<slug>-<unix秒>.md`。
pub fn plan_path(workspace_root: &Path, task: &str, unix_seconds: i64) -> PathBuf {
    let slug = slugify(task);
    let mut buf = workspace_root.join(".dtcloud-code").join("plans");
    buf.push(format!("{slug}-{unix_seconds}.md"));
    buf
}

/// Render the plan file body from the agent's plan text. 对标 OpenCode plan 文件结构
/// (header + goal + status + plan + verify),本仓简化为 header + agent 输出原文,
/// 因 agent 的 plan_prompt 已要求 agent 自己按格式写,这里只加 provenance header.
///
/// `agent_plan` 是 agent 落盘前写的 plan 全文(已含 `# Plan:` 等结构);
/// `task` 是原始用户任务;`unix_seconds` 是落盘时间戳,用于排序与回溯。
pub fn plan_body(task: &str, agent_plan: &str, unix_seconds: i64) -> String {
    let mut s = String::with_capacity(agent_plan.len() + 200);
    s.push_str("<!-- dtcloud-code plan | task: ");
    s.push_str(task.trim());
    s.push_str(" | time: ");
    s.push_str(&unix_seconds.to_string());
    s.push_str(" (unix秒) -->\n\n");
    s.push_str(agent_plan.trim());
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// The `plan_exit` confirmation prompt shown to the user. 对标 OpenCode `plan-exit.txt`
/// 工具描述 + `plan_exit` 工具的 `question.ask` "Plan at `path` is complete. Would you
/// like to switch to the build agent and start implementing?"。本仓走 slash `/plan exit`
/// 由用户主动触发(ReadOnly 下 agent 无法调工具),故这是给用户看的确认语而非工具描述。
pub fn plan_exit_notice(plan_file: &Path) -> String {
    format!(
        "\x1b[1;36mPlan 已落盘 → {}\x1b[0m\n\
         \x1b[1;33m用 `/plan exit` 切到 build mode 开始执行,或继续 `/plan` 迭代。\x1b[0m",
        plan_file.display()
    )
}

/// Slugify a task description into a plan filename stem. 对标 OpenCode plan 文件名
/// (用 session id,本仓用 task 描述因无 session-per-plan 概念).纯函数,无 I/O.
///
/// 规则:取前 40 字符(按 char,中文不爆),把空格/标点替成 `-`,折叠连续 `-`,
/// 裁首尾 `-`,空或全标点回 `untitled`。保留中日韩字母与数字(对标本仓 AGENTS 的
/// Chinese Code Support)。
fn slugify(task: &str) -> String {
    let trimmed = task.trim();
    if trimmed.is_empty() {
        return "untitled".to_string();
    }
    let mut out: String = trimmed
        .chars()
        .take(40)
        .map(|c| {
            if c.is_alphanumeric() {
                c
            } else if c.is_whitespace() || c.is_ascii_punctuation() {
                '-'
            } else {
                c // 中日韩等非 ASCII 字母保留
            }
        })
        .collect();
    // 折叠连续 `-` + 裁首尾
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    while out.starts_with('-') {
        out.remove(0);
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "untitled".to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from("/tmp/ws")
    }

    #[test]
    fn plan_read_only_allowlist_rejects_every_write_surface() {
        // 与桌面端旧测同一断言面（现上移为共享事实源）：写面全部隐藏。
        for name in [
            "write_file",
            "edit_file",
            "move_file",
            "bash",
            "apply_patch",
            "search_replace",
            "subagent",
            "memory_remember",
            "mcp_custom_tool",
        ] {
            assert!(
                !plan_read_only_tool(name),
                "{name} must be hidden in plan mode"
            );
        }
        assert!(plan_read_only_tool("read_file"));
        assert!(plan_read_only_tool("find_references"));
        assert!(plan_read_only_tool("web_search"));
    }

    #[test]
    fn build_read_only_registry_hides_everything_off_allowlist() {
        struct FakeTool(String);

        #[async_trait::async_trait]
        impl crate::tool::Tool for FakeTool {
            fn name(&self) -> &str {
                &self.0
            }
            fn description(&self) -> &str {
                "fake"
            }
            fn schema(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            async fn execute(&self, _args: serde_json::Value) -> crate::error::Result<String> {
                Ok("ok".to_string())
            }
        }

        let mut base = crate::tool::Registry::new();
        for name in ["read_file", "bash", "write_file", "web_search"] {
            base.register(std::sync::Arc::new(FakeTool(name.to_string())));
        }
        let filtered = build_read_only_registry(&base);
        let mut names: Vec<&str> = filtered.list().iter().map(|t| t.name()).collect();
        names.sort_unstable();
        assert_eq!(names, vec!["read_file", "web_search"]);
    }

    #[test]
    fn plan_reply_prompt_is_reply_based_not_file_based() {
        // 守护语义：回复式提示词不得指引 write_file 落盘（那与只读注册表
        // 矛盾）；落盘语义属于 TUI 的 plan_prompt。
        let reply = plan_reply_prompt();
        assert!(reply.starts_with(PLAN_REPLY_PROMPT_MARKER));
        assert!(reply.contains("最终回复必须是一份可直接审阅和执行的 Markdown 计划"));
        assert!(!reply.contains("write_file"));
        let tui = plan_prompt();
        assert!(tui.contains("write_file"));
    }

    #[test]
    fn strip_plan_reply_prompt_restores_base_idempotently() {
        let base = "你是 DTCode，企业级 AI 编码助手";
        let stacked = format!("{base}\n\n{}", plan_reply_prompt());
        assert_eq!(strip_plan_reply_prompt(&stacked), base);
        // 未叠加时原样返回。
        assert_eq!(strip_plan_reply_prompt(base), base);
        // plan → build → plan 循环后仍能还原（叠加前先 strip 的幂等性）。
        let re_stacked = format!(
            "{}\n\n{}",
            strip_plan_reply_prompt(&stacked),
            plan_reply_prompt()
        );
        assert_eq!(re_stacked, stacked);
    }

    #[test]
    fn plan_path_shape_and_slug() {
        let p = plan_path(&root(), "fix bug in parser", 1_700_000_000);
        assert_eq!(
            p,
            PathBuf::from("/tmp/ws/.dtcloud-code/plans/fix-bug-in-parser-1700000000.md")
        );
    }

    #[test]
    fn plan_path_empty_task_uses_untitled() {
        let p = plan_path(&root(), "", 100);
        assert_eq!(
            p,
            PathBuf::from("/tmp/ws/.dtcloud-code/plans/untitled-100.md")
        );
    }

    #[test]
    fn plan_path_whitespace_only_task_uses_untitled() {
        let p = plan_path(&root(), "   \n  ", 100);
        assert_eq!(
            p,
            PathBuf::from("/tmp/ws/.dtcloud-code/plans/untitled-100.md")
        );
    }

    #[test]
    fn plan_path_truncates_long_task_to_40_chars() {
        let long = "a".repeat(80);
        let p = plan_path(&root(), &long, 1);
        let stem = p.file_stem().unwrap().to_str().unwrap();
        // stem = "aaaa...(40 个 a)-1"
        let slug_part = stem.rsplit('-').nth(1).unwrap();
        assert_eq!(slug_part.len(), 40, "slug truncated to 40 chars");
    }

    #[test]
    fn plan_path_preserves_chinese() {
        let p = plan_path(&root(), "修复解析器 bug", 2);
        let s = p.to_str().unwrap();
        assert!(s.contains("修复解析器"), "CJK preserved in path: {s}");
        // space → dash
        assert!(!s.contains(" "), "no spaces in path: {s}");
    }

    #[test]
    fn plan_path_punctuation_to_dash() {
        let p = plan_path(&root(), "feat: add /plan command!", 3);
        // The slug portion (stem minus "-<unix>") must have punctuation → dash.
        // We rsplit_once on '-' so path separators and the timestamp suffix
        // don't pollute the check, and the entire slug is inspected.
        let stem = p.file_stem().unwrap().to_str().unwrap();
        let slug = stem.rsplit_once('-').unwrap().0;
        assert!(!slug.contains(':'), "no colon in slug: {slug}");
        assert!(!slug.contains('/'), "no slash in slug: {slug}");
        assert!(!slug.contains('!'), "no bang in slug: {slug}");
        assert!(slug.contains("plan"), "task words kept: {slug}");
    }

    #[test]
    fn plan_path_collapses_consecutive_dashes() {
        let p = plan_path(&root(), "a   b !!! c", 4);
        let s = p.to_str().unwrap();
        assert!(!s.contains("--"), "no consecutive dashes: {s}");
    }

    #[test]
    fn plan_path_trims_leading_trailing_dashes() {
        let p = plan_path(&root(), "  hi  ", 5);
        let s = p.to_str().unwrap();
        assert!(s.contains("hi-5.md"), "trimmed: {s}");
        assert!(!s.contains("-hi"), "no leading dash before slug: {s}");
    }

    #[test]
    fn plan_body_has_provenance_header_and_preserves_content() {
        let body = plan_body("fix the bug", "# Plan: fix the bug\n\nstep 1", 99);
        assert!(
            body.starts_with("<!-- dtcloud-code plan |"),
            "header: {body}"
        );
        assert!(body.contains("time: 99"), "timestamp: {body}");
        assert!(body.contains("# Plan: fix the bug"), "content kept: {body}");
        assert!(body.ends_with('\n'), "trailing newline");
    }

    #[test]
    fn plan_body_adds_trailing_newline_if_missing() {
        let body = plan_body("t", "no newline at end", 1);
        assert!(body.ends_with('\n'), "added newline: {body:?}");
    }

    #[test]
    fn plan_body_trims_whitespace() {
        let body = plan_body("  t  ", "  plan\n\n", 1);
        assert!(body.contains("| task: t |"), "task trimmed: {body}");
        // content trimmed but internal newlines kept
        assert!(body.contains("plan\n"), "content trimmed: {body}");
    }

    #[test]
    fn plan_prompt_is_static_and_mentions_key_constraints() {
        let p = plan_prompt();
        assert!(p.contains("plan mode"), "prompt mentions plan mode");
        assert!(
            p.contains(".dtcloud-code/plans/"),
            "prompt mentions plan dir"
        );
        assert!(p.contains("子代理"), "prompt forbids subagent");
        assert!(p.contains("read-only"), "prompt mentions read-only tools");
    }

    #[test]
    fn plan_exit_notice_includes_path() {
        let p = PathBuf::from("/tmp/ws/.dtcloud-code/plans/fix-1.md");
        let n = plan_exit_notice(&p);
        assert!(n.contains("fix-1.md"), "notice has path: {n}");
        assert!(n.contains("/plan exit"), "notice hints switch: {n}");
    }

    #[test]
    fn slugify_all_punctuation_falls_back_to_untitled() {
        let p = plan_path(&root(), "!@#$%^&*()", 1);
        let s = p.to_str().unwrap();
        assert!(s.contains("untitled"), "all-punctuation → untitled: {s}");
    }
}
