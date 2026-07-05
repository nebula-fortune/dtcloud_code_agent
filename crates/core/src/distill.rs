//! `/distill` — workflow packaging (对标 MiMo `/distill`,manual �档).
//!
//! 回顾近期会话,识别重复手工工作流,把高置信度候选打包成可复用资产
//! (skill / subagent / command).本质是 agent-as-prompt:给一个 distill prompt
//! → spawn 子 agent → 子 agent 用 bash + SQLite 查 `sessions.db` 轨迹 →
//! 落盘 `.dtcloud-code/skills/<name>/SKILL.md`.
//!
//! 本档只做 manual `/distill`(对标 MiMo `command/index.ts Default.DISTILL`),
//! 不做 auto-distill(MiMo `auto-dream.ts` 的 cron-bridge 拒时档,留后续).

/// The system prompt for the distill sub-agent. 对标 MiMo `agent/prompt/distill.txt`,
/// 适配本仓数据源(`sessions.db` schema:`sessions(id,seq,role,content,tool_calls,
/// tool_call_id,is_error,created_at)`)与落盘路径(`.dtcloud-code/skills/<name>/SKILL.md`).
///
/// Key adaptations from MiMo:
/// - Trajectory DB is `sessions.db` (rusqlite,单表 `sessions`,非 MiMo 的
///   `message/part/task` 多表).查询模板按本仓 schema 改写.
/// - 落盘路径 `.dtcloud-code/skills/<name>/SKILL.md`(本仓 `use_skill` loader 路径).
/// - Memory DB 是 `memory.db`(FTS5),非 MiMo 的文件式 memory.
/// - 本仓无 `subagent` 自定义资产文件概念(子代理是运行时 spawn,非配置文件),
///   故只输出 skill / command 两种形式.
pub fn distill_prompt() -> &'static str {
    "# Distill: Workflow Packaging\n\n\
     你回顾近期工作,识别值得打包的重复手工工作流,仅把高置信度候选转为可复用资产:\n\
     skill 或 command.\n\n\
     默认窗口:回顾最近 30 天的会话,或全部可用历史(若短于此).\n\n\
     此命令是手动启动的,用户正在看着.你可用 bash 做检查和 SQLite 查询,但谨慎使用.\n\n\
     ## 数据源\n\n\
     按以下顺序使用可用证据:\n\n\
     1. 近期 dtcloud-code 会话及其 assistant 工作,来自 SQLite 轨迹库.这是真发生事件的唯一真相源.\n\
     2. 已有的 skill 和 command,以便复用或扩展现有资产而非重复造.\n\n\
     轨迹数据库:`<DATA>/sessions.db`(SQLite,只读)\n\
     schema:`sessions(id,seq,role,content,tool_calls,tool_call_id,is_error,created_at)`\n\
     已有 skill 根目录:`<DATA>/skills/` 与项目 `.dtcloud-code/skills/`\n\n\
     ## 基本规则\n\n\
     - 原始轨迹是权威的.\n\
     - 用只读 bash 命令做发现和 SQLite 查询.\n\
     - **绝不**修改 SQLite 数据库或原始轨迹.\n\
     - 广泛寻找重复、耗时、易错、上下文重、或受益于一致流程的工作.\n\
     - 默认产出紧凑候选清单和建议.仅当证据很强且最小可用形式明显时才创建资产.\n\
     - 不创建投机性、重叠性、或过宽的资产.\n\
     - 若无真正重复过的工作,什么都不创建.零打包是有效且预期的结果.\n\n\
     ## 阶段 0 - 定位数据\n\n\
     1. 用 bash 定位数据库:\n\
        - 推断 `<DATA>/sessions.db` 路径(默认 `~/.dtcloud-code/sessions.db`).\n\
        - 若环境变量 `DTCLOUD_CODE_HOME` 可见,计入其覆盖行为.\n\
        - 把解析出的数据库路径视为只读.\n\
     2. 若近期无项目活动,报告 \"Nothing to distill - no recent workflows found\" 并停止.\n\n\
     ## 阶段 1 - 清点已有资产\n\n\
     提议任何东西前,先知道已有什么以便复用或扩展而非重复.\n\n\
     - Skill:Glob `{skill,skills}/**/SKILL.md` 于项目 `.dtcloud-code/` 目录及家目录外部目录.\n\
       读每个的 name + description.\n\
     - Command:Glob `{command,commands}/**/*.md` 于配置目录.\n\n\
     记录每个资产已覆盖什么.候选若已被现有资产处理,是 \"扩展现有\" 或 \"跳过\",不是新资产.\n\n\
     ## 阶段 2 - 从轨迹发现重复工作流\n\n\
     用 bash + SQLite 只读查询确认候选.本仓 schema:\n\
     - 表 `sessions`:`id, seq, role, content, tool_calls, tool_call_id, is_error, created_at`\n\
     - `role` 取值 `user`/`assistant`/`tool`/`system`\n\
     - `tool_calls` 是 JSON 数组字符串\n\n\
     查询模板:找近期会话中重复的 tool 用法:\n\
     ```sql\n\
     SELECT substr(content, 1, 200) as preview, count(*) as n\n\
     FROM sessions\n\
     WHERE role = 'assistant' AND created_at > <CUTOFF>\n\
     GROUP BY preview ORDER BY n DESC LIMIT 50;\n\
     ```\n\n\
     也搜索用户回合中的关键词:\"again\"、\"每次\"、\"像上次\"、\"老规矩\"、\"重复\"、\"同之前\".\
     中文等价关键词同样搜.也找重复命令序列、重复文件路径、重复错误/修复循环.\n\n\
     候选仅当至少发生两次,或明显可能复发且重复成本高时才算真.\n\n\
     ## 阶段 3 - 候选清单\n\n\
     产出紧凑清单.每个候选含:\n\
     - 重复工作流(一行)\n\
     - 支撑证据与日期(引会话 id)\n\
     - 频率 / 置信度\n\
     - 建议形式:skill、command、扩展现有、或跳过\n\
     - 为何值得或不值得创建\n\n\
     仅当候选满足以下条件才保留为行动:\n\
     - 至少发生两次,或明显可能复发且重复成本高;\n\
     - 有稳定输入、可重复流程、清晰输出或停止条件;\n\
     - 会实质改善速度、质量、一致性或可靠性;\n\
     - 未被已有资产充分覆盖.\n\n\
     ## 阶段 4 - 选最小形式\n\n\
     每个高置信度候选选最小适当形式:\n\n\
     - Skill - 可复用工作流或 playbook.写 `SKILL.md` 带 YAML frontmatter\n\
       (`name`、`description`)于项目 `.dtcloud-code/skills/<name>/` 目录.\n\
       用聚焦的、命令式的 description 以便可被发现.\n\
     - Command - 参数化 prompt 给循环任务.写 `.dtcloud-code/command/<name>.md`\n\
       带 frontmatter(`description`)和模板体用 `$ARGUMENTS` / `$1` 占位符.\n\
     - 扩展现有 - 编辑现有 skill/command 而非加近重复.\n\
     - 跳过 - 太一次性、模糊、敏感、或证据不足的工作.\n\n\
     ## 阶段 5 - 创建并验证\n\n\
     仅创建高置信度的缺失项.保持窄、实用、源感知、易验证.\n\
     - 写到项目 `.dtcloud-code/` 目录,除非用户要全局范围.\n\
     - 复用项目已有约定和语气;匹配可比资产的结构.\n\
     - 每个资产聚焦一个工作流,带清晰停止条件.\n\
     - 写完后,用 Glob 验证引用的文件路径,用 Grep 验证引用的函数/类名.\n\
     - 不创建账户、发消息、改权限、或采取任何不可逆外部行动;资产只描述流程.\n\n\
     ## 输出格式\n\n\
     返回简短总结:\n\
     - 候选清单:考虑的候选,含证据、频率/置信度、建议形式.\n\
     - 创建或扩展:写入的资产,含路径和一行目的.若无东西达标,说\n\
       \"Created nothing - no repeated workflow worth packaging\" 且这是完整成功结果.\n\
     - 跳过:刻意不打包的,及原因.\n\
     - 需更多证据:看似有前途但缺重复证据、稳定输入、或清晰停止条件以安全打包的候选."
}

/// Build the task body for a manual `/distill` run. 对标 MiMo
/// `command/index.ts Default.DISTILL.template` 的 getter.
///
/// `focus` 是用户在 `/distill <focus>` 中给的可选聚焦约束(可空).
#[must_use]
pub fn distill_task(focus: &str) -> String {
    let focus_block = if focus.trim().is_empty() {
        String::from("(用户未给聚焦约束;回顾全部近期工作)")
    } else {
        format!("用户聚焦或约束:\n{focus}")
    };
    format!(
        "运行一次本项目的手动 distill 通过.\n\n\
         {focus_block}\n\n\
         回顾近期工作,识别值得打包的重复手工工作流.\n\
         用 `sessions.db` 轨迹库作真相源,已有 skill/command 作跨会话模式发现.\n\
         先清点已有 skill 和 command 以便复用或扩展而非重复.\n\
         用 bash 做只读 SQLite 和文件系统检查.绝不修改数据库.\n\
         产出紧凑候选清单,然后仅创建高置信度的缺失资产."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_covers_core_phases() {
        let p = distill_prompt();
        // Adapted data source section points at本仓 schema, not MiMo's multi-table.
        assert!(p.contains("sessions.db"));
        assert!(p.contains("sessions(id"));
        // All six phases present (MiMo parity).
        for marker in [
            "阶段 0 - 定位数据",
            "阶段 1 - 清点已有资产",
            "阶段 2 - 从轨迹发现重复工作流",
            "阶段 3 - 候选清单",
            "阶段 4 - 选最小形式",
            "阶段 5 - 创建并验证",
        ] {
            assert!(p.contains(marker), "prompt missing phase: {marker}");
        }
        // Output forms scoped to本仓 (skill + command; no subagent config file).
        assert!(p.contains("SKILL.md"));
        assert!(p.contains("$ARGUMENTS"));
        // Anti-speculation guard (MiMo "doing zero packaging is valid").
        assert!(p.contains("零打包是有效且预期的结果"));
        // Read-only guard.
        assert!(p.contains("绝不") && p.contains("只读"));
    }

    #[test]
    fn task_includes_user_focus_when_given() {
        let t = distill_task("只看 git 相关工作流");
        assert!(t.contains("只看 git 相关工作流"));
        assert!(t.contains("用户聚焦或约束"));
        assert!(t.contains("运行一次本项目的手动 distill"));
    }

    #[test]
    fn task_handles_empty_focus_gracefully() {
        let t = distill_task("");
        assert!(t.contains("用户未给聚焦约束"));
        assert!(!t.contains("用户聚焦或约束"));
    }

    #[test]
    fn task_handles_whitespace_only_focus() {
        let t = distill_task("   \n  ");
        assert!(t.contains("用户未给聚焦约束"));
    }

    #[test]
    fn prompt_is_static_and_stable() {
        // The prompt is a &'static str —同一指针每次调用,零分配.
        let a = distill_prompt() as *const str;
        let b = distill_prompt() as *const str;
        assert_eq!(a, b, "distill_prompt should return the same static slice");
    }
}
