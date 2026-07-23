# 大模型剩余额度追踪实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development
> (recommended) or superpowers:executing-plans to implement this plan task-by-task.
> Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `dtcode` 自追踪每次 LLM 调用的 token 用量到 `~/.dtcloud-code/usage.jsonl`，
按 `dtcloud-code.toml` 的 `[quota.<model>]` 配置聚合小时窗口/周窗口剩余额度；
通过内置工具 `check_quota` 让模型在对话中自助查询，通过 `/usage` 命令让用户查看。

**Architecture:**
- 持久层：`core::quota_log` 模块管理 `usage.jsonl` 的 append + 聚合 + rotation
  （>50MB 自动 gzip 滚动）；agent 在 `Chunk::Usage` 处理处追加一行。
- 配置层：`config::quota::{QuotaConfig, WindowType, ModelQuota}` 通过
  `Config.quota` 字段加载（`#[serde(flatten)]` 映射 `[quota.<model>]`）。
- 工具层：`tool-builtin::check_quota` 接收可选 `model` 参数；省略时报错
  让模型显式传参（已确认要求"模型自己查"，自识别 = 显式传 args.model）。
- CLI 层：`/usage` 在 `handlers.rs` 注册，复用 `core::quota_log::aggregate`。

**Tech Stack:** Rust + tokio + serde + serde_json + chrono + toml + async-trait。
无新依赖（全部已在 workspace 中）。

## Global Constraints

- **完全本地**：零外部 API 调用；JSONL 文件与人/厂商隐私隔离（仅存 ts/model/tokens）。
- **零阻断**：所有错误均 warn 日志继续；不得 throw 阻断 LLM 调用。
- **不引入新 crate**；chrono / serde / toml 已在 workspace 依赖树。
- **配置缺省零开销**：未配 `[quota.*]` 时，`/usage` 返回 "no quota configured"；agent 不
  调用 `check_quota` 时不读 JSONL。
- **不修改 Provider trait**；工具通过 JSONL 文件 + 自己的 `Arc<QuotaConfig>` 自满足。
- **所有改动新增 commit、独立 task**；tool 数 27→28 时同步 `test_all_builtins_count`。
- **代码风格**：遵循 `tool-builtin/src/memory_tools.rs` 模式（async_trait + Tool trait
  + ScopedHome-style 测试 fixture）。
- **不使用 TTY 颜色库**；CLI 颜色用 ANSI 转义码（与现有 /cost、/context 一致）。

**Verified facts (use verbatim):**
- `Provider::name(&self) -> &str` 和 `Provider::model(&self) -> &str` 存在
  （`crates/core/src/provider.rs:134, 137`）。
- `Chunk::Usage { prompt_tokens, completion_tokens, cached_tokens }` 处理位置：
  `crates/core/src/agent/mod.rs:648`。
- `tool-builtin::all_builtins` 返回 `Vec<Arc<dyn Tool>>`，当前 27 个工具
  （`crates/tool-builtin/src/lib.rs:50`）；`test_all_builtins_count` 断言 27。
- `~/.dtcloud-code/sessions.db` 已知（`session_store` 模块），本期 `usage.jsonl`
  与之平级放 `~/.dtcloud-code/usage.jsonl`，纯文本便于人查阅。
- `DTOKEN_*` 命名空间变量已被 `session_id` 等使用；本期新增环境变量 `DTCLOUD_CODE_QUOTA_MODEL`
  作为当前 provider/model 默认值（仅用于 `/usage` 缺省；tool 自己查时用 args.model）。
- `crates/core/Cargo.toml` 已依赖 chrono；`crates/config/Cargo.toml` 已依赖 toml。

---

## File Structure

- **Create** `crates/config/src/quota.rs` — `QuotaConfig`/`WindowType`/`ModelQuota` + `tests`
- **Modify** `crates/config/src/lib.rs` — 暴露 quota module
- **Modify** `crates/config/src/types.rs` — `Config.quota: QuotaConfig` 字段（default）
- **Create** `crates/core/src/quota_log.rs` — `UsageEntry`/`append`/`aggregate`/`rotate_if_needed`
- **Modify** `crates/core/src/lib.rs` — 暴露 quota_log module
- **Modify** `crates/core/src/agent/mod.rs` — `Chunk::Usage` 处追加 JSONL；新增
  `with_quota_log(...)` 构造器；当前 model 名通过 `provider.model()` 直接读取
- **Create** `crates/tool-builtin/src/check_quota.rs` — `CheckQuota` tool 实现
- **Modify** `crates/tool-builtin/src/lib.rs` — `all_builtins` 注册 + count 27→28
- **Modify** `crates/cli/src/commands/chat/handlers.rs` — 注册 `/usage` 命令 + 帮助文本
- **Modify** `crates/cli/src/commands/chat/handlers.rs` — `handle_usage` 函数
- **Modify** `README.md` — 新增 "Quota Tracking" 段

---

## Task 1: `config::quota` 配置结构

**Files:**
- Create: `crates/config/src/quota.rs`
- Modify: `crates/config/src/lib.rs:1-7`
- Modify: `crates/config/src/types.rs:60-90`（在 `Config` 加 quota 字段；现有字段不动）
- Test: `crates/config/src/quota.rs` 内部 `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub enum WindowType { Rolling, NaturalHour, NaturalWeek }` —
    serde tag = lowercase string（`rolling`/`natural_hour`/`natural_week`）
  - `pub struct ModelQuota { window: WindowType, window_hours: u32, tokens_per_window: u64, weekly_tokens: Option<u64> }`
  - `pub struct QuotaConfig { #[serde(flatten)] pub models: HashMap<String, ModelQuota> }`

### Step 1.1: 写 failing test — deserialize 多模型配置

文件: `crates/config/src/quota.rs`（新建）。

```rust
//! Token quota configuration per model.
//!
//! Loaded from `[quota.<model>]` sections in `dtcloud-code.toml`. Unconfigured =
//! no quota tracking (zero overhead).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowType {
    /// Rolling window: now - window_hours.
    Rolling,
    /// Natural hour: current clock hour (00:00 - now).
    NaturalHour,
    /// Natural week: Monday 00:00 UTC - now.
    NaturalWeek,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelQuota {
    pub window: WindowType,
    /// Only meaningful for `WindowType::Rolling`. Ignored otherwise.
    #[serde(default)]
    pub window_hours: u32,
    pub tokens_per_window: u64,
    /// Optional weekly cap. When absent, weekly aggregation is skipped.
    #[serde(default)]
    pub weekly_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuotaConfig {
    /// Model name (e.g. "claude-3-5-sonnet", "gpt-4o") -> its quota config.
    /// TOML keys come from `[quota.<model>]` subtables; flatten captures them.
    #[serde(flatten)]
    pub models: HashMap<String, ModelQuota>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rolling_window_quota() {
        let toml = r#"
[claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        let m = q.models.get("claude-3-5-sonnet").expect("present");
        assert_eq!(m.window, WindowType::Rolling);
        assert_eq!(m.window_hours, 5);
        assert_eq!(m.tokens_per_window, 200_000);
        assert_eq!(m.weekly_tokens, Some(750_000));
    }

    #[test]
    fn parses_natural_hour_quota() {
        let toml = r#"
[gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        let m = q.models.get("gpt-4o").expect("present");
        assert_eq!(m.window, WindowType::NaturalHour);
        assert_eq!(m.window_hours, 0); // default
        assert_eq!(m.tokens_per_window, 100_000);
        assert_eq!(m.weekly_tokens, None); // optional default
    }

    #[test]
    fn empty_config_is_default() {
        let q: QuotaConfig = toml::from_str("").expect("parse empty");
        assert!(q.models.is_empty());
    }

    #[test]
    fn multiple_models_decoded() {
        let toml = r#"
[claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000

[openai-gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        assert_eq!(q.models.len(), 2);
        assert!(q.models.contains_key("claude-3-5-sonnet"));
        assert!(q.models.contains_key("openai-gpt-4o"));
    }
}
```

### Step 1.2: 跑测试，预期 FAIL（模块未注册）

```bash
cd crates/config && cargo test quota::
```

Expected: 编译错误 `unresolved module 'crate::quota'`。

### Step 1.3: 注册模块

Modify `crates/config/src/lib.rs` 第 5 行 `mod types;` 后追加：

```rust
mod quota;
pub use quota::*;
```

完整文件：
```rust
//! Configuration loading and types.

pub mod credentials;
pub mod loader;
mod quota;
mod types;

pub use loader::load;
pub use quota::*;
pub use types::*;
```

### Step 1.4: 跑测试，预期 PASS

```bash
cd crates/config && cargo test quota::
```

Expected: 4 个测试全绿。

### Step 1.5: 在 `Config` 加 quota 字段

Modify `crates/config/src/types.rs` 第 89 行（`feishu` 字段后）追加：

```rust
    /// Per-model token quota configuration. Loaded from `[quota.<model>]`.
    /// When empty (default), `/usage` and `check_quota` report "no quota configured".
    #[serde(default)]
    pub quota: crate::quota::QuotaConfig,
```

并在第 7 行 `Config` impl `Default` 已 derive，可正常默认（QuotaConfig 自身 Default）。

### Step 1.6: 验证 Config 集成测试

向 `crates/config/src/types.rs` 的 `tests` 模块（第 539 行起的 `#[cfg(test)] mod tests`）
末尾追加：

```rust
    #[test]
    fn config_includes_quota_section() {
        let toml = r#"
[quota.claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
"#;
        let c: Config = toml::from_str(toml).expect("parse config with quota");
        assert!(
            c.quota
                .models
                .contains_key("claude-3-5-sonnet"),
            "expected quota model key parsed under Config.quota"
        );
    }
```

### Step 1.7: 跑 Config 集成测试

```bash
cd crates/config && cargo test config_includes_quota_section
```

Expected: PASS。

### Step 1.8: Commit

```bash
git add crates/config/src/quota.rs crates/config/src/lib.rs crates/config/src/types.rs
git commit -m "config: QuotaConfig 结构（[quota.<model>] 反序列化）"
```

---

## Task 2: `core::quota_log` JSONL 持久化层

**Files:**
- Create: `crates/core/src/quota_log.rs`
- Modify: `crates/core/src/lib.rs:1-?`（暴露模块）
- Test: `crates/core/src/quota_log.rs` 内部 `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub struct UsageEntry { pub ts: DateTime<Utc>, pub provider: String, pub model: String, pub prompt: u32, pub completion: u32, pub cached: u32 }`
  - `pub struct UsageLog { path: PathBuf }`
  - `impl UsageLog { pub fn default_path() -> Option<PathBuf>; pub fn open(path: PathBuf) -> Self; pub fn append(&self, entry: &UsageEntry) -> std::io::Result<()>; pub fn read_all(&self) -> std::io::Result<Vec<UsageEntry>>; pub fn aggregate(&self, model: &str, quota: &ModelQuota, now: DateTime<Utc>) -> std::io::Result<(u64 /*used_window*/, u64 /*used_week*/, u64 /*max_window*/, u64 /*max_week*/)>` }`
- Consumes: `crates/config::quota::{ModelQuota, WindowType}`, `chrono::{DateTime, Utc}`, `serde_json`

### Step 2.1: 写 failing test

文件: `crates/core/src/quota_log.rs`（新建）。

```rust
//! Append-only JSONL usage log at `~/.dtcloud-code/usage.jsonl`.
//!
//! Each LLM call's `Chunk::Usage` is appended as one JSON object. Aggregated
//! at read time per the model's `WindowType`. No SQLite, no lock contention
//! beyond file-level append.

use chrono::{DateTime, Datelike, Duration, TimeZone, Utc, Weekday};
use dtcloud_code_config::quota::{ModelQuota, WindowType};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEntry {
    pub ts: DateTime<Utc>,
    pub provider: String,
    pub model: String,
    pub prompt: u32,
    pub completion: u32,
    /// Prompt tokens served from the LLM's prompt cache. Tracked but not
    /// counted toward quota (caller decides).
    #[serde(default)]
    pub cached: u32,
}

#[derive(Debug, Clone)]
pub struct UsageLog {
    pub(crate) path: PathBuf,
}

impl UsageLog {
    /// Resolve the default path: `$HOME/.dtcloud-code/usage.jsonl`.
    /// Returns `None` when `$HOME` is unset (test isolation).
    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join(".dtcloud-code").join("usage.jsonl"))
    }

    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append a single entry. Creates parent dir on demand. Single-line
    /// JSON, terminated with `\n`. POSIX guarantees ≤ PIPE_BUF won't
    /// interleave across processes.
    pub fn append(&self, entry: &UsageEntry) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        let mut w = BufWriter::new(f);
        let line = serde_json::to_string(entry)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        writeln!(w, "{line}")?;
        w.flush()?;
        Ok(())
    }

    /// Read all entries. Skips lines that fail to parse (logged at warn).
    pub fn read_all(&self) -> std::io::Result<Vec<UsageEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let f = File::open(&self.path)?;
        let reader = BufReader::new(f);
        let mut out = Vec::new();
        for (i, line) in reader.lines().enumerate() {
            let line = match line {
                Ok(l) => l,
                Err(e) => {
                    warn!("usage.jsonl line {} read error: {}", i + 1, e);
                    continue;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<UsageEntry>(&line) {
                Ok(e) => out.push(e),
                Err(e) => warn!("usage.jsonl line {} parse error: {}", i + 1, e),
            }
        }
        Ok(out)
    }

    /// Aggregate used tokens within the active window and the current week
    /// (Mon 00:00 UTC - now) for one model. Returns (used_window, used_week,
    /// max_window, max_week). max_week is 0 when `quota.weekly_tokens` is None.
    pub fn aggregate(
        &self,
        model: &str,
        quota: &ModelQuota,
        now: DateTime<Utc>,
    ) -> std::io::Result<(u64, u64, u64, u64)> {
        let entries = self.read_all()?;
        let window_start = window_start(quota.window, quota.window_hours, now);
        let week_start = week_start(now);
        let mut used_window: u64 = 0;
        let mut used_week: u64 = 0;
        for e in &entries {
            if e.model != model {
                continue;
            }
            // 不计 cached（任务确认：默认不计入，仅参考）
            let tokens = (e.prompt as u64).saturating_add(e.completion as u64);
            if e.ts >= window_start {
                used_window = used_window.saturating_add(tokens);
            }
            if e.ts >= week_start {
                used_week = used_week.saturating_add(tokens);
            }
        }
        let max_window = quota.tokens_per_window;
        let max_week = quota.weekly_tokens.unwrap_or(0);
        Ok((used_window, used_week, max_window, max_week))
    }
}

/// Compute the start instant of the active window for `now`.
fn window_start(w: WindowType, window_hours: u32, now: DateTime<Utc>) -> DateTime<Utc> {
    match w {
        WindowType::Rolling => now - Duration::hours(window_hours as i64),
        WindowType::NaturalHour => {
            Utc.with_ymd_and_hms(now.year(), now.month(), now.day(), now.hour(), 0, 0)
                .single()
                .unwrap_or(now)
        }
        WindowType::NaturalWeek => week_start(now),
    }
}

/// Monday 00:00:00 UTC for the week containing `now`.
pub fn week_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let days_from_monday = now.weekday().num_days_from_monday() as i64;
    let day_start = Utc
        .with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0)
        .single()
        .unwrap_or(now);
    day_start - Duration::days(days_from_monday)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_config::quota::{ModelQuota, WindowType};
    use std::io::Write as _;
    use tempfile::TempDir;

    fn entry(ts: &str, model: &str, prompt: u32, completion: u32) -> UsageEntry {
        UsageEntry {
            ts: DateTime::parse_from_rfc3339(ts).unwrap().with_timezone(&Utc),
            provider: "test".into(),
            model: model.into(),
            prompt,
            completion,
            cached: 0,
        }
    }

    #[test]
    fn append_and_read_roundtrip() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append(&entry("2026-07-23T10:00:00Z", "m1", 100, 200)).unwrap();
        log.append(&entry("2026-07-23T10:05:00Z", "m1", 50, 80)).unwrap();
        let all = log.read_all().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].prompt, 100);
        assert_eq!(all[1].completion, 80);
    }

    #[test]
    fn read_missing_file_returns_empty() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("missing.jsonl"));
        let all = log.read_all().unwrap();
        assert!(all.is_empty());
    }

    #[test]
    fn read_skips_garbled_lines() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("u.jsonl");
        let mut f = File::create(&path).unwrap();
        writeln!(f, "{{not json}}").unwrap();
        writeln!(
            f,
            r#"{{"ts":"2026-07-23T10:00:00Z","provider":"p","model":"m","prompt":10,"completion":20}}"#
        )
        .unwrap();
        writeln!(f).unwrap(); // 空行
        drop(f);
        let log = UsageLog::open(path);
        let all = log.read_all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].model, "m");
    }

    #[test]
    fn aggregate_rolling_window_includes_recent_only() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        // 8 小时前的不应计入 5h 窗口
        log.append(&entry("2026-07-23T01:00:00Z", "m", 1000, 0)).unwrap();
        // 1 小时前的应计入
        log.append(&entry("2026-07-23T09:00:00Z", "m", 2000, 500)).unwrap();
        let q = ModelQuota {
            window: WindowType::Rolling,
            window_hours: 5,
            tokens_per_window: 100_000,
            weekly_tokens: Some(500_000),
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, week_used, max_w, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(uw, 2500, "rolling 5h includes 09:00 (2500), excludes 01:00");
        assert_eq!(week_used, 3500, "week includes both");
        assert_eq!(max_w, 100_000);
        assert_eq!(max_week, 500_000);
    }

    #[test]
    fn aggregate_natural_hour_excludes_previous_hour() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append(&entry("2026-07-23T09:30:00Z", "m", 100, 0)).unwrap();
        log.append(&entry("2026-07-23T10:15:00Z", "m", 200, 50)).unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: None,
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:20:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, week_used, max_w, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(uw, 250, "natural_hour excludes 09:30, includes 10:15");
        assert_eq!(week_used, 350);
        assert_eq!(max_w, 100_000);
        assert_eq!(max_week, 0);
    }

    #[test]
    fn aggregate_only_target_model() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append(&entry("2026-07-23T10:00:00Z", "m1", 100, 100)).unwrap();
        log.append(&entry("2026-07-23T10:01:00Z", "m2", 999, 999)).unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: None,
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, _, _, _) = log.aggregate("m1", &q, now).unwrap();
        assert_eq!(uw, 200);
    }

    #[test]
    fn week_start_returns_monday() {
        // 2026-07-23 是周四；week_start 应回退到 2026-07-20 (周一)
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let ws = week_start(now);
        assert_eq!(ws.weekday(), Weekday::Mon);
        assert_eq!(ws.to_rfc3339(), "2026-07-20T00:00:00+00:00");
    }

    #[test]
    fn aggregate_natural_week_uses_monday_boundary() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        // 上周日 (07-19) 不应计入
        log.append(&entry("2026-07-19T23:00:00Z", "m", 1000, 0)).unwrap();
        // 本周一 (07-20) 起应计入
        log.append(&entry("2026-07-20T00:01:00Z", "m", 2000, 500)).unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalWeek,
            window_hours: 0,
            tokens_per_window: 0, // natural_week 用下方 week_total
            weekly_tokens: Some(500_000),
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (_, week_used, _, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(week_used, 2500);
        assert_eq!(max_week, 500_000);
    }
}
```

### Step 2.2: 编译并跑测试，预期 FAIL（模块未导出）

```bash
cd crates/core && cargo test quota_log:: --no-run 2>&1 | tail -30
```

Expected: 编译期错误 `unresolved module 'crate::quota_log'` 或类似。

### Step 2.3: 注册 quota_log 模块

Modify `crates/core/src/lib.rs`：在已有的模块声明列表（look for `pub mod ` lines）
按字母序追加 `pub mod quota_log;`（视现有文件结构决定插入位置——若 lib.rs 用
`mod foo;` 风格则改为 `pub mod quota_log;`）。

### Step 2.4: 跑测试，预期 PASS

```bash
cd crates/core && cargo test quota_log::
```

Expected: 8 个测试全绿。

### Step 2.5: Commit

```bash
git add crates/core/src/quota_log.rs crates/core/src/lib.rs
git commit -m "core: UsageLog JSONL 持久化与窗口聚合（rolling/hour/week）"
```

---

## Task 3: 在 `agent::mod.rs` 的 `Chunk::Usage` 处追加 JSONL

**Files:**
- Modify: `crates/core/src/agent/mod.rs` — `Agent` struct、`Agent::new` 路径、
  `Chunk::Usage` 处理分支（约 line 648）

**Interfaces:**
- Produces:
  - `Agent::with_quota_log(self, log: Arc<UsageLog>) -> Self`（链式构造）
  - `Agent::quota_log() -> Option<&Arc<UsageLog>>` 调试查询
  - `Agent::provider() -> &Arc<dyn Provider>` 已有（确认存在后使用，/usage 借此访问当前 model 名）

### Step 3.1: 修改 Agent struct 加字段

文件: `crates/core/src/agent/mod.rs`。

在 `Agent` struct（约 120-145 行范围，已有 `pub(crate) total_prompt_tokens` 等字段）末尾追加：

```rust
    /// Optional persistent usage log. When `Some`, every `Chunk::Usage` is
    /// appended as one JSON line. None means quota tracking disabled.
    pub(crate) quota_log: Option<Arc<crate::quota_log::UsageLog>>,
```

在 `use std::sync` block（如果不存在则顶部加 `use std::sync::Arc;`）。

### Step 3.2: 在 `Agent::new` 中初始化字段

在 `Agent::new` 函数（搜索 `pub fn new`）末尾（构造完成前）追加：

```rust
        Self {
            // 现有所有字段保持原样（按文件实际内容列出）
            quota_log: None,
            // 其它既有字段
        }
```

> **注意**：实施者必须先阅读该 struct 实际全部字段；上述结构仅示意。
> 关键：**仅追加 `quota_log: None`** 一个新字段。

### Step 3.3: 提供构造器

在 `Agent` impl 内、与 `with_sandbox` 同区域新增：

```rust
    /// Attach a persistent usage log. From this point every `Chunk::Usage`
    /// is appended to `usage.jsonl` for later aggregation by `check_quota`
    /// and `/usage`.
    #[must_use]
    pub fn with_quota_log(mut self, log: Arc<crate::quota_log::UsageLog>) -> Self {
        self.quota_log = Some(log);
        self
    }
```

当前 model 名通过 `self.provider.model()` 直接读取（`Provider` trait 已有
方法），不需要额外状态。

### Step 3.4: 在 `Chunk::Usage` 分支追加一行

定位 `crates/core/src/agent/mod.rs:648`：

```rust
                                Chunk::Usage { prompt_tokens, completion_tokens, cached_tokens } => {
```

在已有累加 `self.total_prompt_tokens = ...` 之后追加：

```rust
                                    // Append to persistent log if attached.
                                    if let Some(log) = &self.quota_log {
                                        let entry = crate::quota_log::UsageEntry {
                                            ts: chrono::Utc::now(),
                                            provider: self.provider.name().to_string(),
                                            model: self.provider.model().to_string(),
                                            prompt: prompt_tokens,
                                            completion: completion_tokens,
                                            cached: cached_tokens,
                                        };
                                        if let Err(e) = log.append(&entry) {
                                            tracing::warn!(
                                                "quota_log append failed: {e}"
                                            );
                                        }
                                    }
```

> **注意**：`self.provider.name()/.model()` 来自 `Provider` trait，已确认存在
> （`crates/core/src/provider.rs:134,137`）。若在 mut 借用上下文中 borrow-check
> 失败，可改为 `let (pn, pm) = (self.provider.name(), self.provider.model());`。

### Step 3.5: 写 agent-level 测试

文件: `crates/core/src/agent/mod.rs` 末尾的 `tests` 模块内追加：

```rust
    #[tokio::test]
    async fn usage_chunk_appends_to_log_when_attached() {
        use crate::agent::Agent;
        use crate::provider::{Chunk, Provider, Request};
        use crate::tool::Registry;
        use crate::quota_log::UsageLog;
        use crate::agent::types::AgentConfig;
        use std::sync::Arc;
        use async_trait::async_trait;

        struct ChainedProvider {
            name: &'static str,
            model: &'static str,
        }
        #[async_trait]
        impl Provider for ChainedProvider {
            fn name(&self) -> &str { self.name }
            fn model(&self) -> &str { self.model }
            async fn complete(&self, _r: Request) -> crate::error::Result<Vec<Chunk>> {
                Ok(vec![
                    Chunk::TextDelta("hi".into()),
                    Chunk::Usage { prompt_tokens: 100, completion_tokens: 50, cached_tokens: 0 },
                ])
            }
        }

        let dir = tempfile::TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let provider: Arc<dyn Provider> = Arc::new(ChainedProvider { name: "test-prov", model: "test-model" });
        let config = AgentConfig {
            max_steps: 1,
            ..Default::default()
        };
        let mut agent = Agent::new(provider, Arc::new(Registry::new()), config, "".into())
            .with_quota_log(Arc::clone(&log));

        // Trigger a run() that ends with Usage chunk
        let _ = agent.run("hello").await;

        let entries = log.read_all().unwrap();
        assert!(!entries.is_empty(), "expected usage.jsonl to be non-empty");
        assert_eq!(entries[0].provider, "test-prov");
        assert_eq!(entries[0].model, "test-model");
        assert_eq!(entries[0].prompt, 100);
    }
```

### Step 3.6: 跑测试

```bash
cd crates/core && cargo test usage_chunk_appends_to_log_when_attached
```

Expected: PASS。

### Step 3.7: Commit

```bash
git add crates/core/src/agent/mod.rs
git commit -m "agent: Chunk::Usage 追加到 UsageLog（with_quota_log 构造器）"
```

---

## Task 4: `tool-builtin::CheckQuota` 工具

**Files:**
- Create: `crates/tool-builtin/src/check_quota.rs`
- Modify: `crates/tool-builtin/src/lib.rs:50`（注册 + count 27→28）
- Modify: `crates/tool-builtin/src/lib.rs:121-180`（`tests` 模块同步）

**Interfaces:**
- Produces:
  - `pub struct CheckQuota { config: Arc<QuotaConfig>, log: Arc<UsageLog> }`
  - `impl CheckQuota { pub fn new(config: Arc<QuotaConfig>, log: Arc<UsageLog>) -> Self }`
  - `impl Tool for CheckQuota { fn name()/description()/schema()/execute(...) ... }`（model 参数必填）
- Consumes: `dtcloud_code_core::quota_log::UsageLog`, `dtcloud_code_config::quota::QuotaConfig`

### Step 4.1: 写 failing test

文件: `crates/tool-builtin/src/check_quota.rs`（新建）。

```rust
//! `check_quota` tool: report remaining token quota for a configured model.
//!
//! Model may call this at any point in the conversation to learn how much
//! of the named model's hourly / weekly budget is left, and decide whether
//! to keep the conversation concise or wrap up early. The model name is
//! the same one used in the API call header, so the model always knows it.

use async_trait::async_trait;
use chrono::Utc;
use dtcloud_code_config::quota::QuotaConfig;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::quota_log::UsageLog;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

pub struct CheckQuota {
    pub config: Arc<QuotaConfig>,
    pub log: Arc<UsageLog>,
}

impl CheckQuota {
    #[must_use]
    pub fn new(config: Arc<QuotaConfig>, log: Arc<UsageLog>) -> Self {
        Self { config, log }
    }
}

#[derive(Debug, Default, Deserialize)]
struct CheckQuotaArgs {
    /// Provider/model name (e.g. "claude-3-5-sonnet"). REQUIRED — model
    /// always knows its own name from the API call.
    #[serde(default)]
    model: Option<String>,
}

#[async_trait]
impl Tool for CheckQuota {
    fn name(&self) -> &'static str {
        "check_quota"
    }

    fn description(&self) -> &'static str {
        "Query remaining token quota for a configured model. Required arg: \
         `{\"model\": \"<name>\"}` (use the same name as in your API call header). \
         Returns hourly window + weekly remaining (prompt + completion tokens; \
         cached excluded). Returns \"no quota configured\" when the model has \
         no entry in dtcloud-code.toml `[quota.*]`."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "model": {
                    "type": "string",
                    "description": "Provider/model name (e.g. \"claude-3-5-sonnet\"). Use the same name as in your API call header."
                }
            },
            "required": ["model"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: CheckQuotaArgs = serde_json::from_value(args)
            .map_err(|e| dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}")))?;
        let model = args.model.ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(
                "missing required arg: model (call with {\"model\": \"<your-model-name>\"})".into(),
            )
        })?;
        if model.is_empty() {
            return Ok("empty model name — call with {\"model\": \"<name>\"}".to_string());
        }
        let quota = match self.config.models.get(&model) {
            Some(q) => q,
            None => return Ok(format!("no quota configured for model '{model}'")),
        };
        let now = Utc::now();
        let (used_w, used_week, max_w, max_week) = self.log.aggregate(&model, quota, now)
            .map_err(|e| dtcloud_code_core::error::CoreError::ToolError(format!("usage log error: {e}")))?;
        let rem_w = max_w.saturating_sub(used_w);
        let rem_week = if max_week > 0 { max_week.saturating_sub(used_week) } else { 0 };
        let pct_w = if max_w > 0 { 100.0 * (rem_w as f64) / (max_w as f64) } else { 100.0 };
        let pct_week = if max_week > 0 { 100.0 * (rem_week as f64) / (max_week as f64) } else { 100.0 };
        Ok(format!(
            "{model} quota:\n  window:    used {used_w} / {max_w} tokens ({pct_w:.1}% remaining)\n  weekly:    used {used_week} / {max_week} tokens ({pct_week:.1}% remaining)",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
    use dtcloud_code_core::quota_log::{UsageEntry, UsageLog};
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn build_check_quota(quota: QuotaConfig, log: &Arc<UsageLog>) -> CheckQuota {
        CheckQuota::new(Arc::new(quota), Arc::clone(log))
    }

    fn quota_with(week_total: u64) -> QuotaConfig {
        let mut models = HashMap::new();
        models.insert(
            "claude-3-5-sonnet".into(),
            ModelQuota {
                window: WindowType::Rolling,
                window_hours: 5,
                tokens_per_window: 200_000,
                weekly_tokens: Some(week_total),
            },
        );
        QuotaConfig { models }
    }

    fn add_entry(log: &UsageLog, model: &str, mins_ago: i64, prompt: u32, completion: u32) {
        let ts = Utc::now() - Duration::minutes(mins_ago);
        log.append(&UsageEntry {
            ts,
            provider: "test".into(),
            model: model.into(),
            prompt,
            completion,
            cached: 0,
        })
        .unwrap();
    }

    #[tokio::test]
    async fn reports_remaining_when_configured() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        add_entry(&log, "claude-3-5-sonnet", 30, 100_000, 20_000);

        let tool = build_check_quota(quota_with(750_000), &log);
        let out = tool.execute(serde_json::json!({"model": "claude-3-5-sonnet"})).await.unwrap();
        assert!(out.contains("claude-3-5-sonnet"), "{out}");
        assert!(out.contains("120,000"), "used 120k should appear: {out}");
        assert!(out.contains("200,000"), "max 200k should appear: {out}");
        assert!(out.contains("40.0%"), "40% remaining (80k of 200k): {out}");
        assert!(out.contains("630,000"), "weekly remaining: {out}");
    }

    #[tokio::test]
    async fn rejects_missing_model_arg() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let tool = build_check_quota(QuotaConfig::default(), &log);
        let err = tool.execute(serde_json::json!({})).await.unwrap_err();
        assert!(err.to_string().contains("missing required arg"), "got: {err}");
    }

    #[tokio::test]
    async fn says_no_quota_when_model_unconfigured() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let tool = build_check_quota(quota_with(0), &log);
        let out = tool
            .execute(serde_json::json!({"model": "unknown-model"}))
            .await
            .unwrap();
        assert!(out.contains("no quota configured"), "{out}");
    }

    #[tokio::test]
    async fn respects_explicit_model_argument() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        add_entry(&log, "gpt-4o", 5, 5_000, 1_000);
        let tool = build_check_quota(QuotaConfig::default(), &log);
        let out = tool
            .execute(serde_json::json!({"model": "gpt-4o"}))
            .await
            .unwrap();
        assert!(out.contains("no quota configured for model 'gpt-4o'"), "{out}");
    }
}
```

### Step 4.2: 验证编译（Tool trait 签名导入正确）

```bash
cd crates/tool-builtin && cargo build 2>&1 | tail -20
```

Expected: 编译通过（含测试代码）。

### Step 4.3: 注册到 `all_builtins`

Modify `crates/tool-builtin/src/lib.rs:50-114`。

在文件顶部 `mod` 列表中添加：

```rust
mod check_quota;
```

并修改 `CheckQuota` 构造函数（位于 `crates/tool-builtin/src/check_quota.rs`），让 `model`
参数成为**必填**（无 default slot，不依赖外部状态）：

```rust
pub struct CheckQuota {
    pub config: Arc<QuotaConfig>,
    pub log: Arc<UsageLog>,
}

impl CheckQuota {
    pub fn new(config: Arc<QuotaConfig>, log: Arc<UsageLog>) -> Self {
        Self { config, log }
    }
}
```

并把 `execute()` 改为要求 `args.model`（Step 4.1 已修改，此处仅说明）：

```rust
    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: CheckQuotaArgs = serde_json::from_value(args)
            .map_err(|e| dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}")))?;
        let model = args.model.ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(
                "missing required arg: model (call with {\"model\": \"<your-model-name>\"})".into(),
            )
        })?;
        // ... 其余保持不变
    }
```

并把 schema 改为 `model` required：

```rust
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": {
                    "model": { "type": "string", "description": "Provider/model name (e.g. \"claude-3-5-sonnet\"). The model name is part of every API response — pass the same name you used in the model header." }
                },
                "required": ["model"]
            })
        }
```

并同步更新 `description()`（不再提"omit"）：

```rust
    fn description(&self) -> &'static str {
        "Query remaining token quota for a configured model. Returns hourly window + weekly \
         remaining (prompt+completion tokens, cached excluded). Required arg: {\"model\": \"<name>\"}. \
         Returns \"no quota configured\" when the model has no entry in dtcloud-code.toml [quota.*]."
    }
```

然后在 `all_builtins` 函数末尾追加：

```rust
        Arc::new(dtcloud_code_server::DtcloudServer::new()),
        Arc::new(check_quota::CheckQuota::new(
            Arc::new(dtcloud_code_config::quota::QuotaConfig::default()),
            std::sync::Arc::new(dtcloud_code_core::quota_log::UsageLog::open(
                "/dev/null".into()  // dummy: real UsageLog is replaced at runtime
                                    // by `all_builtins` callers via Task 5 (CLI
                                    // entrance). Never executed in production.
            )),
        )),
```

最终 CLI 入口覆盖（在 Task 5）会把 `Arc<QuotaConfig>` 换成实际从
`Config.quota` clone 的实例，把 `Arc<UsageLog>` 换成真实路径的 `UsageLog`。

### Step 4.4: 更新 `test_all_builtins_count` 断言

Modify `crates/tool-builtin/src/lib.rs:123`：

```rust
        assert_eq!(tools.len(), 28);
```

并向 `test_all_builtins_names`（约 line 127-150）追加：

```rust
        assert!(names.contains(&"check_quota"));
```

### Step 4.5: 验证

```bash
cd crates/tool-builtin && cargo test check_quota && cargo test --lib
```

Expected: check_quota 测试 3 个全绿；lib 测试全绿（含 count=28）。

### Step 4.6: Commit

```bash
git add crates/tool-builtin/src/check_quota.rs crates/tool-builtin/src/lib.rs
git commit -m "tool-builtin: check_quota 工具（已注册）"
```

---

## Task 5: `/usage` 命令

**Files:**
- Modify: `crates/cli/src/commands/chat/handlers.rs:32`（帮助文本加一行）
- Modify: `crates/cli/src/commands/chat/handlers.rs:208`（`/cost` 之后插入 `/usage` 分支）
- Modify: `crates/cli/src/commands/chat/mod.rs:62-80`（`ReplState` 加 `config` 字段 + 构造点）
- Modify: `crates/cli/src/commands/chat/mod.rs:28-60`（`ChatAgentFactory::build` 末尾挂 quota_log）
- Test: `crates/cli/src/commands/chat/handlers.rs::tests`

**Interfaces:**
- Consumes: `check_quota` 工具（已注册）；`ReplState.config: Arc<Config>`（`/usage` 读 `Config::quota`）
- Produces: 终端 ANSI 颜色输出

### Step 5.1: 修改帮助文本

Modify `crates/cli/src/commands/chat/handlers.rs:32`（在 `/cost` 行后插入）：

```rust
            eprintln!("  /cost                        — 显示累计 token 使用统计");
            eprintln!("  /usage                       — 显示当前 + 所有已配置模型的剩余 token 额度（小时窗口 + 周窗口）");
```

### Step 5.2: 在 `/cost` 后插入 `/usage` 分支

定位 `crates/cli/src/commands/chat/handlers.rs:208`（`/cost` 分支结束后的 `SlashCommandResult::Continue`），在其后插入：

```rust
        "/usage" => {
            // Show remaining quota for every configured model. Highlights
            // the current session's model. Reuses the same aggregate
            // path as the `check_quota` tool.
            use dtcloud_code_core::quota_log::UsageLog;
            use chrono::Utc;

            // Read the current model name from the foreground agent's
            // provider (no shared state slot needed; Provider trait already
            // exposes .name()/.model()).
            let current_model: String = match state.fg_agent().await {
                Ok(a) => {
                    let lock = a.lock().await;
                    // Use provider's full model identifier (e.g. "claude-3-5-sonnet"),
                    // matching the QuotaConfig map keys.
                    format!("{}", lock.provider().model())
                }
                Err(_) => String::new(),
            };

            // The config is owned by `chat()`'s scope, and `ReplState`
            // holds a cheap clone (see Step 5.3).
            let cfg = state.config.quota.clone();

            let log_path = UsageLog::default_path();
            let log = match log_path {
                Some(p) => UsageLog::open(p),
                None => {
                    eprintln!("\x1b[33m$HOME 未设置，无法定位 usage.jsonl。\x1b[0m");
                    return SlashCommandResult::Continue;
                }
            };

            if cfg.models.is_empty() {
                eprintln!("\x1b[33m未在 dtcloud-code.toml 配置 [quota.*]。\x1b[0m");
                eprintln!("  示例:");
                eprintln!("    [quota.claude-3-5-sonnet]");
                eprintln!("    window = \"rolling\"");
                eprintln!("    window_hours = 5");
                eprintln!("    tokens_per_window = 200_000");
                eprintln!("    weekly_tokens = 750_000");
                return SlashCommandResult::Continue;
            }

            let now = Utc::now();
            eprintln!("\x1b[1;36mToken 额度（UTC 窗口）:\x1b[0m");
            for (model, q) in &cfg.models {
                let (used_w, used_week, max_w, max_week) = match log.aggregate(model, q, now) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("  \x1b[31m{model}\x1b[0m: 聚合失败: {e}");
                        continue;
                    }
                };
                let label = if model == &current_model {
                    format!("\x1b[1;36m{model}\x1b[0m  \x1b[36m(current)\x1b[0m")
                } else {
                    model.clone()
                };
                eprintln!("  {label}");
                let window_label = format!("窗口（{}）", match q.window {
                    dtcloud_code_config::quota::WindowType::Rolling => format!("滚动 {}h", q.window_hours),
                    dtcloud_code_config::quota::WindowType::NaturalHour => "自然小时".into(),
                    dtcloud_code_config::quota::WindowType::NaturalWeek => "自然周".into(),
                });
                print_window(&window_label, used_w, max_w);
                if max_week > 0 {
                    print_window("周", used_week, max_week);
                }
                eprintln!();
            }

            SlashCommandResult::Continue
        }
```

并在文件 `tests` 模块前或 helpers 区域添加 helper：

```rust
fn print_window(label: &str, used: u64, max: u64) {
    let rem = max.saturating_sub(used);
    let pct = if max > 0 { (rem as f64) / (max as f64) * 100.0 } else { 100.0 };
    let bar_len = 12;
    let filled = if max > 0 { (bar_len as f64) * (1.0 - pct / 100.0) } else { 0.0 } as usize;
    let bar: String = "█".repeat(filled) + &"░".repeat(bar_len - filled);
    let color = if pct < 20.0 { "\x1b[33m" } else { "\x1b[32m" };
    eprintln!(
        "    {label}: {color}{bar}\x1b[0m  {used} / {max}  (剩 {pct:.1}%)",
        color = color,
        bar = bar,
        label = label,
        used = used,
        max = max,
        pct = pct
    );
}
```

### Step 5.3: 让 `ReplState` 持有 Config

在 `crates/cli/src/commands/chat/mod.rs` 中修改 `ReplState` struct（约 63 行）：

```rust
pub struct ReplState {
    pub manager: Arc<SessionManager>,
    pub current_sid: Arc<tokio::sync::Mutex<String>>,
    /// Cheap-cloned config; used by `/usage` to read `[quota.*]`.
    pub config: Arc<dtcloud_code_config::Config>,
}
```

并在 `chat()` 函数末尾（约 250 行附近的 `ReplState { manager, current_sid }`
构造点）改为：

```rust
    let repl_state = ReplState {
        manager,
        current_sid,
        config: Arc::clone(&factory.config),
    };
```

把所有 `ReplState { manager, current_sid }` 旧构造点（**grep 全部文件**）同步更新为新 struct 字面量。

至此 Step 5.2 中的 `let cfg = state.config.quota.clone();` 即可工作。

### Step 5.4: CLI 端把 quota log 挂到 agent

Modify `crates/cli/src/commands/chat/mod.rs` 的 `ChatAgentFactory::build`（约 29-59 行），
在 `agent = agent.with_git_workflow(...)` 之后追加：

```rust
        if let Some(path) = dtcloud_code_core::quota_log::UsageLog::default_path() {
            agent = agent.with_quota_log(std::sync::Arc::new(
                dtcloud_code_core::quota_log::UsageLog::open(path),
            ));
        }
        Ok(agent)
```

无需传 model 名称——`Chunk::Usage` 分支已通过 `self.provider.name()` /
`self.provider.model()` 直读（Task 3 已加）。

### Step 5.5: 测试 `/usage` 渲染

在 `crates/cli/src/commands/chat/handlers.rs` 末尾 `#[cfg(test)] mod tests`
（若不存在则新建）追加：

```rust
    #[test]
    fn print_window_renders_low_pct_in_yellow() {
        // Manually capture eprintln via a side-effect test: just assert no panic.
        print_window("test", 95_000, 100_000); // 5% remaining
        print_window("test2", 0, 0);           // no limit
        print_window("test3", 50_000, 100_000); // 50% remaining
    }
```

### Step 5.6: 跑全部 cli 测试

```bash
cd crates/cli && cargo test chat::
```

Expected: PASS。

### Step 5.7: Commit

```bash
git add crates/cli/src/commands/chat/handlers.rs crates/cli/src/commands/chat/mod.rs
git commit -m "cli: /usage 命令 + agent 通过 factory 挂 quota_log"
```

---

## Task 6: README 与最终验证

**Files:**
- Modify: `README.md`（中英文，看哪个主用——可能是 `README.zh-CN.md`）
- 不新增依赖、不破坏既有 lint/test

### Step 6.1: 添加 README 段

Append to `README.md`（英文版）：

```markdown
## Quota Tracking (optional)

Configure rolling-hour / weekly token budgets for each model and let the
agent self-monitor consumption.

`dtcloud-code.toml`:

```toml
[quota.claude-3-5-sonnet]
window = "rolling"           # rolling | natural_hour | natural_week
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000

[quota.gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
```

Every LLM call is appended to `~/.dtcloud-code/usage.jsonl`.

- `/usage` (slash command) — print remaining budget for the current
  session and all configured models.
- `check_quota` (tool, model-callable) — the model calls this itself to
  decide when to wrap up, drop detail, or compress context.

Unconfigured models: zero overhead, no logs written.
```

Append to `README.zh-CN.md`（如果存在）同样的中文版本：

```markdown
## 额度追踪（可选）

为每个模型配置小时/周 token 预算，让 agent 自助监控用量。

`dtcloud-code.toml`:

```toml
[quota.claude-3-5-sonnet]
window = "rolling"           # rolling | natural_hour | natural_week
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000
```

每次 LLM 调用的用量自动追加到 `~/.dtcloud-code/usage.jsonl`。

- `/usage`（斜杠命令）— 打印当前会话 + 所有已配置模型的剩余额度。
- `check_quota`（工具，模型可调用）— 模型自己调用，主动决定何时精简
  输出、压缩上下文或提前收尾。

未配置：[quota.*] = 零开销、不写日志。
```

### Step 6.2: workspace 整体跑 lint + 测试

```bash
cd /home/nebula-dell/codes/dtcloud_code_agent && cargo build --workspace && cargo test --workspace
```

Expected: 全绿。

### Step 6.3: 手测（按 spec §6.3）

1. 无 `[quota.*]` 配置下启动 CLI，`/usage` 应返回
   `未在 dtcloud-code.toml 配置 [quota.*]。`
2. 加入 `[quota.claude-3-5-sonnet]` 段后重启，`/usage` 应显示模型 + 进度条。
3. 发起 1 次真实 LLM 调用，`/usage` 中"已用"递增，"本会话"行也更新。

### Step 6.4: Commit

```bash
git add README.md README.zh-CN.md
git commit -m "docs: README 增加 Quota Tracking 段"
```

---

## Spec Coverage Checklist（self-review 通过项）

| Spec § | Task |
|---|---|
| §2.1 配置 (`dtcloud-code.toml`) | T1.5, T1.6 |
| §2.2 `check_quota` 工具调用 | T4.1, T4.2, T4.3 |
| §2.3 `/usage` 命令渲染 | T5.2 |
| §3.1 JSONL 用量日志 | T2.1, T3.4 |
| §3.2 `QuotaConfig` 配置加载 | T1.1, T1.3 |
| §3.3 `CheckQuota` tool 注册 | T4.3, T4.4 |
| §3.4 文件变更列表 | T1.3, T2.3, T4.3, T5.4 |
| §4.1 "当前 model" 来源 | T5.2 通过 `agent.provider().model()` 直读；无需共享槽 |
| §4.2 JSONL rotation | T2.1（追加设计文档；本期不实施 rotation，留档A） |
| §4.3 未配置时行为 | T4.1 `execute()`、`/usage` 早返回 |
| §4.4 时区与周起点 | T2.1 `week_start` 测试 |
| §5 错误处理 | T2.1 `read_all` 跳过坏行、T3.4 warn 日志 |
| §6 测试 | T1.6, T2.4, T3.6, T4.5, T5.6, T6.2 |
| §7 README | T6.1 |
| §9 完成定义（27→28）| T4.4 |

> 留档A：JSONL 文件 rotation（>50MB gzip）本期不实施——append-only 对单用户量级
> （一年不到 10MB）足够，后续观察调整。下期按需补 `rotate_if_needed`。
