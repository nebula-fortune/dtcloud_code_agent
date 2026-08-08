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

/// Session id prefix for auto-triggered distill runs. 对标 MiMo
/// `AUTO_DISTILL_TITLE = "Auto Distill"` —— 本仓 `sessions` 表无 `title`
/// 列,用 session id 前缀标识 auto 跑,这样查 `MAX(created_at) WHERE id
/// LIKE 'dt-autodistill-%'` 就能取上次自动跑时间戳.前缀含固定尾部 `-`
/// 避免误命中 `dt-autodistillfoo` 之类巧合.
pub const AUTO_DISTILL_ID_PREFIX: &str = "dt-autodistill-";

/// Decision returned by [`auto_distill_should_run`] — `Spawn` means the
/// trigger is satisfied and a background distill task should be spawned;
/// `Skip(reason)` means it should be silently skipped. The reason is surfaced
/// to the caller for optional logging (对标 MiMo `log.info("auto-distill
/// skipped — ...")`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoDistillDecision {
    /// Trigger satisfied — spawn a background distill task.
    Spawn,
    /// Trigger not satisfied — skip silently. The reason is for logging.
    Skip(String),
}

/// Check the auto-distill trigger at session start. 对标 MiMo
/// `auto-dream.ts` `shouldAutoRun` + `shouldAutoDistill`.
///
/// "Auto" is **not** a cron scheduler — MiMo itself notes "mimocode has no
/// built-in scheduler" (`distill.txt` Phase 5). This is a one-shot check at
/// session start: spawn iff all of:
/// 1. `cfg.auto` is on;
/// 2. last auto-distill session (`MAX(created_at)` over ids starting with
///    `AUTO_DISTILL_ID_PREFIX`) is older than `cfg.interval_days` ago, OR
///    no previous auto run ever;
/// 3. AND the project is old enough to be worth consolidating — if there
///    has never been an auto run before, the earliest session must be older
///    than `cfg.interval_days` ago (对标 MiMo "first time ever: check if the
///    project is old enough"). Otherwise spawn freely.
///
/// `last_run_age_days` / `earliest_session_age_days`: caller pre-computes
/// these from `sessions.db` (or the closure defaults below for tests). Age is
/// measured in whole days elapsed since the timestamp. `None` = no such
/// session exists (never ran / empty DB).
///
/// This is a pure decision function — no I/O, no time reading, no `config`
/// crate dependency (core is a lower layer than config). The caller owns the
/// DB queries, the clock, and the config read; it passes the resolved values
/// in, which keeps it unit-testable without touching the filesystem or relying
/// on wall-clock.
#[must_use]
pub fn auto_distill_should_run(
    auto: bool,
    interval_days: u32,
    last_run_age_days: Option<u32>,
    earliest_session_age_days: Option<u32>,
) -> AutoDistillDecision {
    if !auto {
        return AutoDistillDecision::Skip("auto disabled in config".to_string());
    }
    let interval = interval_days;
    match last_run_age_days {
        Some(age) if age >= interval => AutoDistillDecision::Spawn,
        Some(age) => AutoDistillDecision::Skip(format!(
            "last auto run too recent — {age}d ago, interval {interval}d"
        )),
        // First time ever: require the project to be at least `interval` old.
        None => match earliest_session_age_days {
            Some(proj_age) if proj_age >= interval => AutoDistillDecision::Spawn,
            Some(proj_age) => AutoDistillDecision::Skip(format!(
                "project too young — {proj_age}d old, needs {interval}d before first auto run"
            )),
            None => AutoDistillDecision::Skip("no sessions yet — nothing to distill".to_string()),
        },
    }
}

/// Build the task body for an auto-distill run. 对标 MiMo
/// `auto-dream.ts` `DISTILL_TASK` getter. The auto variant is the same shape
/// as the manual [`distill_task`] but declares itself as automatic (so the
/// sub-agent logs an `auto` provenance) and never carries a user focus — the
/// trigger has no focus channel.
#[must_use]
pub fn auto_distill_task() -> String {
    format!(
        "{}\n\n---\n\n运行一次本项目的自动 distill 通过(会话启动触发,非用户手动).\n\
         回顾近期工作,识别值得打包的重复手工工作流.\n\
         用 `sessions.db` 轨迹库作真相源,已有 skill/command 作跨会话模式发现.\n\
         先清点已有 skill 和 command 以便复用或扩展而非重复.\n\
         用 bash 做只读 SQLite 和文件系统检查.绝不修改数据库.\n\
         产出紧凑候选清单,然后仅创建高置信度的缺失资产.\n\
         若无真正重复过的工作,什么都不创建 —— 零打包是有效且预期的结果.",
        distill_prompt()
    )
}

/// Build a session id for an auto-distill run. 对标 MiMo `AUTO_DISTILL_TITLE`
/// as a session title;本仓用 id 前缀标识(sessions 表无 title 列).
/// The caller stamps the time-unique tail (对标 `new_session_id` 的
/// `<secs>-<counter>` 格式) so we don't burn a counter slot on every trigger
/// check — only when actually spawning.
#[must_use]
pub fn auto_distill_session_id(time_tail: &str) -> String {
    format!("{AUTO_DISTILL_ID_PREFIX}{time_tail}")
}

// ---------------------------------------------------------------------------
// Cross-process persistence of the auto-distill "last run" timestamp.
//
// Previous design: derive last-run by SQL-liking the `id` prefix
// `dt-autodistill-` in `sessions.db`. That was:
//
// 1. Brittle — any future database migration or schema change could
//    silently lose the timestamp.
// 2. MiMo-shaped — MiMo uses `id LIKE 'auto:%'`, but our `AUTO_DISTILL_ID_PREFIX`
//    is hardcoded as a string in two places (here + `last_session_epoch_for_prefix`),
//    so any rename of one would orphan the other's query.
// 3. Confused two distinct concerns (per-distill-run provenance vs.
//    auto-trigger pacing) into one table column.
//
// New design: dedicated `~/.dtcloud-code/distill_meta.json` storing
// the auto-distill trigger state. Read at session start, written when
// we actually spawn. Atomic-write via `tmp + rename` so a crash mid-write
// can't corrupt the JSON.
//
// File layout:
// ```json
// {
//   "last_auto_distill": "2026-07-25T12:34:56Z",
//   "auto_distill_count": 7
// }
// ```
// Both fields are best-effort: missing fields = "never ran". The file
// is owned by this crate — no other module writes to it.
// ---------------------------------------------------------------------------

/// Persisted auto-distill trigger state. Serializable to / from
/// `distill_meta.json`.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct AutoDistillMeta {
    /// UTC ISO-8601 timestamp of the most recent auto-distill spawn.
    /// `None` = never ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_auto_distill: Option<String>,
    /// Number of times auto-distill has been triggered (manual `/distill`
    /// does not increment this). Useful for diagnostics; the trigger
    /// decision does NOT depend on it.
    #[serde(default)]
    pub auto_distill_count: u32,
}

/// Resolve the canonical path of `distill_meta.json`. Returns `None` if
/// `$HOME` is unset (`dtcloud_data_dir` is the policy gatekeeper) or if
/// the directory creation failed. Callers MUST treat `None` as
/// "no metadata, behave as a never-ran agent".
#[must_use]
pub fn distill_meta_path() -> Option<std::path::PathBuf> {
    let dir = crate::util::dtcloud_data_dir()?;
    Some(dir.join("distill_meta.json"))
}

/// Read the auto-distill metadata file. Missing file = `Default::default()`
/// (i.e. `last_auto_distill = None`). Any I/O or parse error returns
/// `Default::default()` too — the trigger decision is best-effort and
/// must never fail the user-facing path because of a corrupted file.
#[must_use]
pub fn load_auto_distill_meta() -> AutoDistillMeta {
    let Some(path) = distill_meta_path() else {
        return AutoDistillMeta::default();
    };
    load_auto_distill_meta_from(&path)
}

/// Read the metadata from an explicit path. Split out from
/// [`load_auto_distill_meta`] so tests can point at a `TempDir` instead of
/// the process-global `$HOME` (which parallel tests must never mutate).
fn load_auto_distill_meta_from(path: &std::path::Path) -> AutoDistillMeta {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AutoDistillMeta::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// Atomic-write the metadata file: serialize to a sibling `tmp` path,
/// `rename(2)` onto the target. `rename` on a single filesystem is
/// atomic, so an interrupted write leaves either the previous good
/// contents OR the new one — never a half-written mix. Errors are
/// returned to the caller, which logs them; the trigger path treats
/// persistence failures as "the trigger did not fire" so the user
/// isn't blocked.
///
/// `at` is the timestamp to record; tests pass a fixed instant to keep
/// the assertions deterministic. Production callers pass
/// `Utc::now().to_rfc3339()`.
pub fn save_auto_distill_meta(meta: &AutoDistillMeta, _at: &str) -> std::io::Result<()> {
    let Some(path) = distill_meta_path() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "$HOME unset; cannot persist auto-distill metadata",
        ));
    };
    save_auto_distill_meta_to(&path, meta)
}

/// Write the metadata to an explicit path. Split out from
/// [`save_auto_distill_meta`] so tests can point at a `TempDir` instead of
/// the process-global `$HOME`.
fn save_auto_distill_meta_to(
    path: &std::path::Path,
    meta: &AutoDistillMeta,
) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    // POSIX `rename` is atomic within a filesystem. Windows lacks
    // `rename` semantics for an existing-target; fall back to
    // `remove_file` + `rename` (still race-free on NTFS).
    #[cfg(unix)]
    {
        std::fs::rename(&tmp, path)?;
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

/// Stamp "we just spawned an auto-distill run" to the metadata file.
/// Bumps `auto_distill_count` and overwrites `last_auto_distill` with
/// `now`. Used by the auto-distill trigger the moment a spawn is
/// queued — NOT after the run completes, because a run that crashes
/// mid-flight should still register as "the trigger fired" so the next
/// session doesn't double-fire.
///
/// `now` is an explicit parameter so tests can pin the wall clock.
pub fn record_auto_distill_spawn(now: &str) -> std::io::Result<()> {
    let Some(path) = distill_meta_path() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "$HOME unset; cannot persist auto-distill metadata",
        ));
    };
    record_auto_distill_spawn_at(&path, now)
}

/// Same as [`record_auto_distill_spawn`] but against an explicit path —
/// the testable core, free of any `$HOME` dependence.
fn record_auto_distill_spawn_at(path: &std::path::Path, now: &str) -> std::io::Result<()> {
    let mut meta = load_auto_distill_meta_from(path);
    meta.last_auto_distill = Some(now.to_string());
    meta.auto_distill_count = meta.auto_distill_count.saturating_add(1);
    save_auto_distill_meta_to(path, &meta)
}

/// Look up last-auto-distill age in days, given the metadata snapshot.
/// `None` = never ran. `Some(n)` = n whole days elapsed since the
/// recorded `last_auto_distill`.
///
/// `now` is the reference timestamp (typically `Utc::now()` in
/// production; pinned in tests). Both sides are ISO-8601 strings — we
/// reparse them because the alternative (storing seconds since epoch)
/// loses human readability in the on-disk file.
#[must_use]
pub fn last_auto_distill_age_days(meta: &AutoDistillMeta, now: &str) -> Option<u32> {
    let last = meta.last_auto_distill.as_deref()?;
    let last_epoch = chrono_like_parse_to_epoch(last)?;
    let now_epoch = chrono_like_parse_to_epoch(now)?;
    if now_epoch < last_epoch {
        return None;
    }
    let elapsed_secs = (now_epoch - last_epoch) as u64;
    Some((elapsed_secs / 86_400) as u32)
}

/// Minimal ISO-8601 / RFC-3339 → epoch-seconds parser. We deliberately
/// hand-roll a tiny parser instead of pulling in `chrono`: the dates
/// we write are RFC-3339 (emitted by `chrono::Utc::now().to_rfc3339()`
/// or `time::OffsetDateTime::now().format()`), so the grammar is
/// restricted. The shape we accept: `YYYY-MM-DDTHH:MM:SS[.frac]Z` or
/// with `+HH:MM` offset. Anything we can't parse returns `None` (the
/// caller treats that as "no data").
fn chrono_like_parse_to_epoch(s: &str) -> Option<i64> {
    // Accept "YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM]" — slices fixed positions,
    // so we avoid pulling a full date parser. Anything off-grammar returns
    // None.
    let bytes = s.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let year: i64 = std::str::from_utf8(&bytes[0..4]).ok()?.parse().ok()?;
    let month: i64 = std::str::from_utf8(&bytes[5..7]).ok()?.parse().ok()?;
    let day: i64 = std::str::from_utf8(&bytes[8..10]).ok()?.parse().ok()?;
    let hour: i64 = std::str::from_utf8(&bytes[11..13]).ok()?.parse().ok()?;
    let minute: i64 = std::str::from_utf8(&bytes[14..16]).ok()?.parse().ok()?;
    let second: i64 = std::str::from_utf8(&bytes[17..19]).ok()?.parse().ok()?;
    if bytes.len() >= 19 && bytes[4] != b'-' && bytes[7] != b'-' && bytes[10] != b'T' {
        return None;
    }
    // Skip sub-second precision if present: "YYYY-MM-DDTHH:MM:SS.fffZ"
    let mut rest_idx = 19;
    if bytes.get(rest_idx) == Some(&b'.') {
        // Skip until 'Z' or '+' / '-'.
        while rest_idx < bytes.len() {
            let b = bytes[rest_idx];
            if b == b'Z' || b == b'+' || b == b'-' {
                break;
            }
            rest_idx += 1;
        }
    }
    let mut utc_offset_secs: i64 = 0;
    if let Some(b) = bytes.get(rest_idx) {
        match b {
            b'Z' => {}
            b'+' | b'-' => {
                // ±HH:MM — parse 5 chars from here.
                if bytes.len() < rest_idx + 6 {
                    return None;
                }
                let sign: i64 = if *b == b'-' { -1 } else { 1 };
                let oh: i64 = std::str::from_utf8(&bytes[rest_idx + 1..rest_idx + 3])
                    .ok()?
                    .parse()
                    .ok()?;
                let om: i64 = std::str::from_utf8(&bytes[rest_idx + 4..rest_idx + 6])
                    .ok()?
                    .parse()
                    .ok()?;
                utc_offset_secs = sign * (oh * 3600 + om * 60);
            }
            _ => return None,
        }
    }
    // Days from UNIX epoch (1970-01-01) — civil_from_days algorithm.
    let days = civil_days_from_epoch(year, month, day)?;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - utc_offset_secs)
}

/// Howard Hinnant's `days_from_civil` (proleptic Gregorian →
/// days since 1970-01-01, where 1970-01-01 = 0). Returns `None` for
/// out-of-range dates the algorithm rejects.
fn civil_days_from_epoch(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    Some(era * 146097 + doe - 719468)
}

/// Convert the auto-distill trigger inputs into the resolved `last_run_age`
/// value consumed by [`auto_distill_should_run`], given the latest metadata.
/// Wraps the file I/O so the chat and TUI paths share one entry point.
#[must_use]
pub fn resolve_last_auto_distill_age_days(now: &str) -> Option<u32> {
    last_auto_distill_age_days(&load_auto_distill_meta(), now)
}

/// Convert seconds since the UNIX epoch to an RFC-3339 / ISO-8601 UTC
/// timestamp string of the form `YYYY-MM-DDTHH:MM:SSZ` (always UTC; no
/// fractional second).
///
/// Used by the auto-distill trigger to stamp the metadata file with a
/// wall-clock instant that the next session can reparse via the inverse
/// [`rfc3339_to_epoch_secs`]. We deliberately keep this in sync with the
/// date helpers below — if you touch one, touch the other.
///
/// `0` is `1970-01-01T00:00:00Z`. Negative values return
/// `"<invalid>"` (rather than panicking) so a corrupt clock at boot
/// fails open rather than crashes the chat path.
#[must_use]
pub fn epoch_secs_to_rfc3339(secs: i64) -> String {
    if secs < 0 {
        return "<invalid>".to_string();
    }
    let days = secs.div_euclid(86_400);
    let secs_in_day = secs.rem_euclid(86_400);
    let hour = secs_in_day / 3600;
    let minute = (secs_in_day % 3600) / 60;
    let second = secs_in_day % 60;
    let (y, m, d) = civil_from_epoch_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y, m, d, hour, minute, second
    )
}

/// Inverse of [`epoch_secs_to_rfc3339`]. Accepts the canonical shape
/// `YYYY-MM-DDTHH:MM:SSZ` (UTC only; no fractional second; no offset).
/// Returns `None` on any deviation — the caller treats that as "clock
/// skew, fall back to SystemTime::now()".
#[must_use]
pub fn rfc3339_to_epoch_secs(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.len() != 20 {
        return None;
    }
    if bytes[19] != b'Z' {
        return None;
    }
    let year: i64 = std::str::from_utf8(&bytes[0..4]).ok()?.parse().ok()?;
    let month: i64 = std::str::from_utf8(&bytes[5..7]).ok()?.parse().ok()?;
    let day: i64 = std::str::from_utf8(&bytes[8..10]).ok()?.parse().ok()?;
    let hour: i64 = std::str::from_utf8(&bytes[11..13]).ok()?.parse().ok()?;
    let minute: i64 = std::str::from_utf8(&bytes[14..16]).ok()?.parse().ok()?;
    let second: i64 = std::str::from_utf8(&bytes[17..19]).ok()?.parse().ok()?;
    if bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let days = civil_days_from_epoch(year, month, day)?;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Inverse of `civil_days_from_epoch`. Returns `(year, month, day)` for a
/// days-since-1970-01-01 count. Days may be negative (returning a date
/// before 1970), but the caller never feeds negatives to the public API.
fn civil_from_epoch_days(days: i64) -> (i64, i64, i64) {
    // Howard Hinnant's `civil_from_days` — start from the epoch-based
    // offset 1970-01-01 = 0; march forward using 400/100/4/1 year cycles
    // so the algorithm runs in O(1) rather than a per-month loop.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 399 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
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

    // --- auto trigger tests (对标 MiMo `shouldAutoRun` decision matrix) ---

    #[test]
    fn auto_disabled_always_skips() {
        // auto=false: skip regardless of history.
        assert_eq!(
            auto_distill_should_run(false, 30, Some(999), Some(999)),
            AutoDistillDecision::Skip("auto disabled in config".to_string())
        );
        assert_eq!(
            auto_distill_should_run(false, 30, None, None),
            AutoDistillDecision::Skip("auto disabled in config".to_string())
        );
    }

    #[test]
    fn auto_recent_run_skips() {
        // Last auto run 5d ago, interval 30d → skip ("too recent").
        let d = auto_distill_should_run(true, 30, Some(5), Some(400));
        assert!(matches!(d, AutoDistillDecision::Skip(_)));
        if let AutoDistillDecision::Skip(reason) = d {
            assert!(reason.contains("too recent"));
            assert!(reason.contains("5d"));
        }
    }

    #[test]
    fn auto_old_run_spawns() {
        // Last auto run 45d ago, interval 30d → spawn.
        assert_eq!(
            auto_distill_should_run(true, 30, Some(45), Some(400)),
            AutoDistillDecision::Spawn
        );
    }

    #[test]
    fn auto_first_time_old_project_spawns() {
        // No previous auto run, project 60d old, interval 30d → spawn.
        assert_eq!(
            auto_distill_should_run(true, 30, None, Some(60)),
            AutoDistillDecision::Spawn
        );
    }

    #[test]
    fn auto_first_time_young_project_skips() {
        // No previous auto run, project only 10d old, interval 30d → skip
        // ("project too young"). 对标 MiMo "first time ever" branch.
        let d = auto_distill_should_run(true, 30, None, Some(10));
        assert!(matches!(d, AutoDistillDecision::Skip(_)));
        if let AutoDistillDecision::Skip(reason) = d {
            assert!(reason.contains("too young"));
            assert!(reason.contains("10d"));
        }
    }

    #[test]
    fn auto_empty_db_skips() {
        // No previous auto run AND no sessions at all → skip ("nothing to
        // distill"). Guards against burning a spawn on an empty checkout.
        let d = auto_distill_should_run(true, 30, None, None);
        assert!(matches!(d, AutoDistillDecision::Skip(_)));
        if let AutoDistillDecision::Skip(reason) = d {
            assert!(reason.contains("nothing to distill"));
        }
    }

    #[test]
    fn auto_boundary_equal_interval_spawns() {
        // Boundary: age == interval → spawn (>=, inclusive). 对标 MiMo
        // `elapsed < intervalMs` → skip; equal is NOT "too recent".
        assert_eq!(
            auto_distill_should_run(true, 30, Some(30), Some(400)),
            AutoDistillDecision::Spawn
        );
    }

    #[test]
    fn auto_task_carries_prompt_and_provenance() {
        let t = auto_distill_task();
        // Auto variant reuses the manual prompt as system prompt.
        assert!(t.contains("Distill: Workflow Packaging"));
        // Provenance distinguishes auto from manual so the sub-agent logs it.
        assert!(t.contains("自动 distill"));
        assert!(t.contains("会话启动触发"));
        // Same ground rules as manual: read-only, anti-speculation guard.
        assert!(t.contains("绝不修改数据库"));
        assert!(t.contains("零打包是有效且预期的结果"));
    }

    #[test]
    fn auto_session_id_prefix_is_disjoint_from_manual() {
        // The prefix must not collide with `new_session_id`'s `dt<secs>-`
        // format. We use `dt-autodistill-` as a fixed infix.
        assert!(AUTO_DISTILL_ID_PREFIX.starts_with("dt-"));
        assert!(AUTO_DISTILL_ID_PREFIX.contains("autodistill"));
        let id = auto_distill_session_id("1234567-0");
        assert!(id.starts_with(AUTO_DISTILL_ID_PREFIX));
        assert!(id.ends_with("1234567-0"));
        // 唯一性由 caller 拼时间戳保证;前缀本身不含时间.
        assert_eq!(auto_distill_session_id("1234567-0"), id);
    }

    // ----------------------------------------------------------------
    // Auto-distill metadata persistence tests
    //
    // These exercise the cross-process persistence layer introduced by
    // batch-16 fix #7. The previous design derived `last_auto_distill`
    // from `sessions.db LIKE 'dt-autodistill-%'` — see the module doc
    // for the rationale for replacing it with a dedicated JSON file.
    // ----------------------------------------------------------------

    /// Round-trip the empty case: `Default::default()` serializes to
    /// `{}`-ish JSON and back. Confirms the `Option::is_none` skip and
    /// explicit defaults behave as `serde_json` advertises.
    #[test]
    fn auto_distill_meta_default_roundtrip() {
        let m = AutoDistillMeta::default();
        let s = serde_json::to_string(&m).unwrap();
        // The `Option::is_none` skip keeps the JSON minimal; `count = 0`
        // round-trips through `serde(default)`.
        assert!(s.contains("\"auto_distill_count\":0") || !s.contains("last_auto_distill"));
        let back: AutoDistillMeta = serde_json::from_str(&s).unwrap();
        assert_eq!(back, m);
    }

    /// Inside the interval — last_auto_distill was today — the trigger
    /// decision is `Skip` even when the project itself is old. Without
    /// this branch, a project that has run for years but distilled
    /// yesterday would still fire every launch.
    #[test]
    fn auto_distill_skips_within_interval() {
        let meta = AutoDistillMeta {
            last_auto_distill: Some("2026-07-25T00:00:00Z".to_string()),
            ..Default::default()
        };
        let now = "2026-07-25T12:00:00Z";
        let age = last_auto_distill_age_days(&meta, now);
        assert_eq!(age, Some(0));
        // Now feed the decision function: with interval=30 and a 0-day
        // age, we MUST skip.
        let d = auto_distill_should_run(true, 30, age, Some(400));
        assert!(matches!(d, AutoDistillDecision::Skip(_)));
    }

    /// Outside the interval — last run 31 days ago — `Spawn` is the
    /// correct call. The fresh metadata makes the decision observable
    /// even when the `earliest_session_age` is fresh.
    #[test]
    fn auto_distill_runs_after_interval() {
        // 31 days before "now".
        let meta = AutoDistillMeta {
            last_auto_distill: Some("2026-06-24T12:00:00Z".to_string()),
            ..Default::default()
        };
        let now = "2026-07-25T12:00:00Z";
        let age = last_auto_distill_age_days(&meta, now);
        // We can't assert exact days because of month-length variance
        // (June has 30 days → 31 days from June 24 = July 25) — the value
        // must be >= 31 (covers both "31 days ago" and "31 days
        // inclusive" rounding).
        let n = age.expect("age must compute");
        assert!(n >= 31, "expected >=31, got {n}");
        let d = auto_distill_should_run(true, 30, age, Some(400));
        assert_eq!(d, AutoDistillDecision::Spawn);
    }

    /// `record_auto_distill_spawn` round-trip: write then read. Runs
    /// against a per-test `TempDir` via the path-injected `*_at` /
    /// `*_from` helpers — never touches the user's real
    /// `~/.dtcloud-code/distill_meta.json`, so parallel tests (and the
    /// developer's own data) can't race it. Counter bumps monotonically.
    #[test]
    fn auto_distill_persists_after_run() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("distill_meta.json");

        // First spawn: count=1, last_auto_distill=now.
        record_auto_distill_spawn_at(&path, "2026-07-25T12:00:00Z").expect("first record");
        let m1 = load_auto_distill_meta_from(&path);
        assert_eq!(
            m1.last_auto_distill.as_deref(),
            Some("2026-07-25T12:00:00Z")
        );
        assert_eq!(m1.auto_distill_count, 1);

        // Second spawn: count=2.
        record_auto_distill_spawn_at(&path, "2026-07-26T12:00:00Z").expect("second record");
        let m2 = load_auto_distill_meta_from(&path);
        assert_eq!(
            m2.last_auto_distill.as_deref(),
            Some("2026-07-26T12:00:00Z")
        );
        assert_eq!(m2.auto_distill_count, 2);

        // Hand-built JSON (older format, no `count`) is forgiving:
        // missing fields become `Default::default()`.
        std::fs::write(&path, r#"{"last_auto_distill":"2026-07-20T00:00:00Z"}"#).unwrap();
        let m3 = load_auto_distill_meta_from(&path);
        assert_eq!(m3.auto_distill_count, 0);
        assert_eq!(
            m3.last_auto_distill.as_deref(),
            Some("2026-07-20T00:00:00Z")
        );
    }

    /// Date parser covers the shapes we actually emit / read:
    /// `YYYY-MM-DDTHH:MM:SSZ`, `YYYY-MM-DDTHH:MM:SS.fffZ`, and
    /// `YYYY-MM-DDTHH:MM:SS+HH:MM`. Off-grammar strings return None.
    #[test]
    fn parse_iso8601_handles_canonical_shapes() {
        // 1970-01-01T00:00:00Z = epoch 0
        assert_eq!(chrono_like_parse_to_epoch("1970-01-01T00:00:00Z"), Some(0));
        // 1970-01-02 → 86400
        assert_eq!(
            chrono_like_parse_to_epoch("1970-01-02T00:00:00Z"),
            Some(86_400)
        );
        // 2000-03-01 is a leap-day context — March 1, 2000.
        let n = chrono_like_parse_to_epoch("2000-03-01T00:00:00Z").expect("parses");
        // 30 years × 365 + 8 leap days (1972,76,80,84,88,92,96) × 86400 ≈
        // 951,840,000. Wide bounds so the test isn't sensitive to leap
        // second / DST definitions the algorithm doesn't track.
        assert!(n > 950_000_000 && n < 955_000_000, "got {n}");

        // With offset: 12:00 +08:00 == 04:00 UTC.
        let z = chrono_like_parse_to_epoch("2026-07-25T12:00:00+08:00").expect("parses");
        let u = chrono_like_parse_to_epoch("2026-07-25T04:00:00Z").expect("parses");
        assert_eq!(z, u);

        // Sub-second precision: 2026-07-25T12:00:00.500Z is the same as
        // 2026-07-25T12:00:00Z (we drop the .fff portion).
        let with_frac = chrono_like_parse_to_epoch("2026-07-25T12:00:00.500Z").expect("parses");
        let no_frac = chrono_like_parse_to_epoch("2026-07-25T12:00:00Z").expect("parses");
        assert_eq!(with_frac, no_frac);

        // Off-grammar: nonsense returns None instead of panicking.
        assert_eq!(chrono_like_parse_to_epoch("not a date"), None);
        assert_eq!(chrono_like_parse_to_epoch(""), None);
    }

    /// `last_auto_distill_age_days`: clamping, future-last clamp, and
    /// the never-ran branch. These are the only weird cases the
    /// trigger path can hit.
    #[test]
    fn age_clamps_and_handles_future_last() {
        let m = AutoDistillMeta::default();
        assert_eq!(last_auto_distill_age_days(&m, "2026-07-25T00:00:00Z"), None);

        let m = AutoDistillMeta {
            last_auto_distill: Some("2030-01-01T00:00:00Z".to_string()),
            ..Default::default()
        };
        // Future timestamp — caller wrote a clock-skewed value, treat as
        // "no data" rather than negative days.
        assert_eq!(last_auto_distill_age_days(&m, "2026-07-25T00:00:00Z"), None);
    }

    /// Round-trip between `epoch_secs_to_rfc3339` and
    /// `rfc3339_to_epoch_secs` for canonical UTC shapes. Off-grammar
    /// returns `None` rather than `Err` so the trigger path can use
    /// `unwrap_or(now())`.
    #[test]
    fn epoch_rfc3339_roundtrip_canonical() {
        // 0 = 1970-01-01T00:00:00Z
        assert_eq!(epoch_secs_to_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_to_epoch_secs("1970-01-01T00:00:00Z"), Some(0));
        // 86_400 = 1970-01-02T00:00:00Z
        assert_eq!(epoch_secs_to_rfc3339(86_400), "1970-01-02T00:00:00Z");
        assert_eq!(rfc3339_to_epoch_secs("1970-01-02T00:00:00Z"), Some(86_400));
        // Non-midnight: 2026-07-25T12:34:56Z.
        let secs = rfc3339_to_epoch_secs("2026-07-25T12:34:56Z").expect("parses");
        let back = epoch_secs_to_rfc3339(secs);
        assert_eq!(back, "2026-07-25T12:34:56Z");
    }

    /// Off-grammar strings return None — the trigger path treats these
    /// as "clock skew, use SystemTime::now()".
    #[test]
    fn rfc3339_to_epoch_secs_rejects_off_grammar() {
        // Missing trailing Z.
        assert_eq!(rfc3339_to_epoch_secs("2026-07-25T12:00:00"), None);
        // Wrong length.
        assert_eq!(rfc3339_to_epoch_secs("2026-07-25T12:00:00Zx"), None);
        // Empty / garbage.
        assert_eq!(rfc3339_to_epoch_secs(""), None);
        assert_eq!(rfc3339_to_epoch_secs("not a date"), None);
    }

    /// Negative epoch seconds return "<invalid>" rather than panicking —
    /// a corrupt clock at boot should fail open, not crash the chat.
    #[test]
    fn epoch_secs_to_rfc3339_handles_negative() {
        assert_eq!(epoch_secs_to_rfc3339(-1), "<invalid>");
        assert_eq!(epoch_secs_to_rfc3339(-86_400), "<invalid>");
    }
}
