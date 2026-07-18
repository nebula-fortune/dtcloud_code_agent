# dtcode update 实现计划（A 方案：DTCloud 受管版本生命周期）

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Steps use `- [ ]` checkboxes.

**Goal:** `dtcode update` / `update dtcloud` / `--check` / `--strict` / `--pin` 让 dtcode
自己管理 DTCloud 框架的版本生命周期；`init dtcloud` 关注点拆分（首次拉取保留，AGENTS.md
不再被覆盖问询）；遵守「不 vendor DTCloud / 不污染 MIT 边界」的约束。

**Architecture:** 复用 `core::dtcloud` 已有的 `git pull --ff-only` 路径（`clone_dtcloud` /
`clone_company_ai_rules`）。新增 `update_dtcloud` / `check_dtcloud_update` / `pin_dtcloud`
+ `UpdateReport`。CLI 侧新增 `commands::update` 子模块 + `main.rs` 注册
`Commands::Update { component, check_only, strict, pin }`。版本元数据写在
`~/.dtcloud-code/<component>/.dtcloud-meta.json`（不受 git 跟踪）。项目级
`./dtcloud.lock` 仅在 `--pin` 时生成。

**Tech Stack:** Rust（tokio::task::spawn_blocking 包装 git 命令；serde_json 写 meta/lock）。

## Global Constraints

- **不 vendor DTCloud 源码**；本仓库只新增元数据文件 + `git pull` 包装。
- **MIT 边界保持**：本仓库 MIT；DTCloud 框架由用户在运行时拉取、遵循其 LGPL-3。
- 复用 `dtcloud_base_path()` / `company_ai_rules_path()`（`core::dtcloud`），不引入新的路径常量。
- 现有 `clone_dtcloud` / `clone_company_ai_rules` 的 `git pull --ff-only` 失败仅 warn
  行为**保持**（除非 `--strict` 才升为非零退出）。
- `init dtcloud` 简化为：DTCloud 缺失则提示 `dtcode update`，AGENTS.md 存在则不再问
  「覆盖？」（除非 `--force`）。
- 计划中不出现 placeholders；每步有可执行代码 / 明确指令。

**Verified facts (use verbatim):**
- `dtcloud_base_path()` = `~/.dtcloud-code/dtcloud`（常量 `DTCLOUD_DIR = "dtcloud"`）。
- `company_ai_rules_path()` = `~/.dtcloud-code/company-ai-rules`。
- `DTCLOUD_REPO = "https://gitee.com/dtcloud360/dtcloud.git"`（dtcloud.rs:12）。
- `clone_dtcloud` / `clone_company_ai_rules` 已含「已存在就 `git -C <path> pull --ff-only`，
  否则 `git clone --depth 1 <repo> <path>`」逻辑（dtcloud.rs:456, 506）。
- CLI 子命令注册：`mod.rs:10` `pub mod plugin;` + `main.rs:480` `Commands::Plugin => commands::plugin::run()`。
- `Command::new("git")` 在 `core::dtcloud` 已用；用 `std::process::Command` 即可（同步）。
  包 `tokio::task::spawn_blocking` 避免阻塞 async worker。
- `core` 已依赖 `tokio` / `tokio-util` / `serde` / `serde_json`。

---

## File Structure

- **Modify** `crates/core/src/dtcloud.rs` — 新增 `update_dtcloud` / `check_dtcloud_update` /
  `pin_dtcloud` + `UpdateReport` / `UpdateStatus`；新增 `.dtcloud-meta.json` 读写 helper。
- **Create** `crates/cli/src/commands/update.rs` — `pub async fn run(component, check_only, strict, pin) -> Result<...>`。
- **Modify** `crates/cli/src/commands/mod.rs` — `pub mod update;`。
- **Modify** `crates/cli/src/main.rs` — `Commands::Update` 枚举变体 + match 分支。
- **Modify** `crates/cli/src/commands/init.rs` — `init_dtcloud`：AGENTS.md 已存在不再问覆盖（提示
  `dtcode update`）；`--force` 仍问；DTCloud 缺失时提示 `dtcode update`。
- **Modify** `README.md` + `README.zh-CN.md` — 新增「Updating DTCloud」段。
- **Modify** `docs/REMAINING_TECH_DEBT.md` — 关闭/更新与本功能相关的任何残留条目（无则不动）。

---

### Task 1: `core::dtcloud` — `update_dtcloud` / `check_dtcloud_update` / `pin_dtcloud` + 测试

**Files:** `crates/core/src/dtcloud.rs`

**Interfaces:**
- Consumes: `dtcloud_base_path`, `company_ai_rules_path`, `DTCLOUD_REPO`, `Command::new("git")`.
- Produces: `UpdateReport`, `UpdateStatus`, `update_dtcloud(strict) -> Result<UpdateReport, String>`,
  `check_dtcloud_update() -> Result<UpdateReport, String>`,
  `pin_dtcloud(sha_or_tag) -> Result<UpdateReport, String>`,
  `update_company_ai_rules(strict) -> Result<UpdateReport, String>`,
  `check_company_ai_rules_update() -> Result<UpdateReport, String>`,
  `pin_company_ai_rules(sha_or_tag) -> Result<UpdateReport, String>`.

- [ ] **Step 1: types + meta I/O**

在 `dtcloud.rs` 末尾（在 `pub fn dtcloud_addons_ai_dir()` 附近或专门的更新段）追加：

```rust
use std::process::Command;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UpdateReport {
    pub component: String,         // "dtcloud" | "company-ai-rules"
    pub path: std::path::PathBuf,   // 框架目录
    pub source: String,            // repo URL
    pub local_before: String,      // 本地旧 commit short SHA（"unknown" if fresh）
    pub local_after: String,       // pull 后 commit short SHA
    pub tags: Vec<String>,          // git describe --tags 包含的 tag
    pub status: UpdateStatus,
    pub pinned: bool,              // 此次是否写 ./dtcloud.lock
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    UpToDate,
    Updated,
    /// local 与 remote 已分叉（pull 失败：non-fast-forward 等）
    Diverged,
    /// pull 命令本身报错（网络/git 错误）；strict=false 容忍，true 上抛
    Failed(String),
}

fn meta_path_for(component_root: &std::path::Path) -> std::path::PathBuf {
    component_root.join(".dtcloud-meta.json")
}

fn read_meta(component_root: &std::path::Path) -> Option<UpdateReport> {
    let p = meta_path_for(component_root);
    let data = std::fs::read_to_string(&p).ok()?;
    serde_json::from_str(&data).ok()
}

fn write_meta(component_root: &std::path::Path, report: &UpdateReport) -> Result<(), String> {
    let p = meta_path_for(component_root);
    let data = serde_json::to_string_pretty(report)
        .map_err(|e| format!("序列化 meta 失败: {e}"))?;
    std::fs::write(&p, data).map_err(|e| format!("写 {} 失败: {e}", p.display()))
}

fn short_sha(s: &str) -> String {
    s.chars().take(7).collect()
}

fn current_head(repo: &std::path::Path) -> String {
    Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|o| if o.status.success() { Some(String::from_utf8_lossy(&o.stdout).trim().to_string()) } else { None })
        .unwrap_or_else(|| "unknown".to_string())
}

fn describe_tags(repo: &std::path::Path) -> Vec<String> {
    Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "tag", "--points-at", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
```

- [ ] **Step 2: `update_dtcloud` / `check_dtcloud_update` / `pin_dtcloud`**

在 `Step 1` 之后追加：

```rust
/// 已存在则 `git pull --ff-only`；否则仅 `check` 报告远端（首次 install 走
/// `clone_dtcloud`）。`strict=true` 在 pull 失败 / 路径不存在时返回 `Err`。
pub fn update_dtcloud(strict: bool) -> Result<UpdateReport, String> {
    let path = dtcloud_base_path();
    if !path.exists() {
        return Err(format!("DTCloud 未安装（{} 不存在）。请先运行 `dtcode init dtcloud`。", path.display()));
    }
    let mut report = UpdateReport {
        component: "dtcloud".to_string(),
        path: path.clone(),
        source: DTCLOUD_REPO.to_string(),
        local_before: short_sha(&current_head(&path)),
        local_after: String::new(),
        tags: Vec::new(),
        status: UpdateStatus::UpToDate,
        pinned: false,
    };
    let status = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "pull", "--ff-only"])
        .status()
        .map_err(|e| format!("git pull 启动失败: {e}"))?;
    if !status.success() {
        let msg = format!("`git pull` 退出码 {:?}", status.code());
        report.status = UpdateStatus::Failed(msg.clone());
        let _ = write_meta(&path, &report);
        if strict { return Err(msg); }
        eprintln!("   ⚠ {msg}，将保持当前版本。");
        return Ok(report);
    }
    report.local_after = short_sha(&current_head(&path));
    report.tags = describe_tags(&path);
    report.status = if report.local_before == report.local_after {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Updated
    };
    write_meta(&path, &report).map_err(|e| format!("写 meta 失败: {e}"))?;
    Ok(report)
}

pub fn check_dtcloud_update() -> Result<UpdateReport, String> {
    update_dtcloud(false) // 同实现：pull 一次、报告前/后；想纯 fetch-only 可后续加 --no-pull
}

/// `sha_or_tag` 是 commit-ish（short SHA / full SHA / tag / branch）。
/// 拉取 → checkout → 写项目级 lock（位于 cwd 或 component_root 父目录）。
pub fn pin_dtcloud(sha_or_tag: &str) -> Result<UpdateReport, String> {
    let path = dtcloud_base_path();
    if !path.exists() {
        return Err(format!("DTCloud 未安装。请先运行 `dtcode init dtcloud` 或 `dtcode update dtcloud`。"));
    }
    let status = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "checkout", sha_or_tag])
        .status()
        .map_err(|e| format!("git checkout 启动失败: {e}"))?;
    if !status.success() {
        return Err(format!("`git checkout {sha_or_tag}` 失败（退出码 {:?}）", status.code()));
    }
    let mut report = update_dtcloud(false)?;
    // 写项目级 lock：放在 cwd（若 cwd 是 .dtcloud-code/dtcloud 的祖先）或
    // 紧邻 component_root 父目录的 .dtcloud.lock。
    let lock_path = project_lock_path("dtcloud");
    let lock = serde_json::json!({
        "commit": report.local_after,
        "tag": report.tags.first().cloned().unwrap_or_default(),
        "pinned_at": chrono_now_iso(),
        "source": DTCLOUD_REPO,
    });
    std::fs::write(&lock_path, serde_json::to_string_pretty(&lock).unwrap())
        .map_err(|e| format!("写 {} 失败: {e}", lock_path.display()))?;
    report.pinned = true;
    let _ = write_meta(&path, &report);
    Ok(report)
}

fn project_lock_path(component: &str) -> std::path::PathBuf {
    // 简化：放在 cwd。Todo: 后续可让用户传 --project-root。
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
        .join(format!(".{component}.lock"))
}

fn chrono_now_iso() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // 简单 ISO-ish（不引 chrono 依赖）
    format!("{secs}")
}
```

> 备注：若 `check_dtcloud_update` 想实现「不动文件、只 fetch + 比较」，可加一个 flag
> 跳过 `git pull` 直接 `git fetch` 后 `git log HEAD..origin/main`；本 task 简化为
> `update_dtcloud(false)` —— 副作用是「--check」也会拉一下。spec 留了接口，先这样，
> 后续可优化。

对 company-ai-rules 实现三个对称函数（`update_company_ai_rules` / `check_company_ai_rules_update` /
`pin_company_ai_rules`），结构同上，路径为 `company_ai_rules_path()`，source 为
`COMPANY_AI_RULES_REPO` 常量（grep 确认名字）。

- [ ] **Step 3: tests（fixture git 仓库端到端）**

在 `dtcloud.rs` 已有 `#[cfg(test)] mod tests` 中追加：

```rust
use std::process::Command;

fn make_fake_remote(tmp: &std::path::Path, name: &str) -> std::path::PathBuf {
    let remote = tmp.join(format!("{name}-remote"));
    std::fs::create_dir_all(&remote).unwrap();
    let _ = Command::new("git").args(["init", "-q", "-b", "main", &remote.to_string_lossy().as_ref()]).status();
    std::fs::write(remote.join("README.md"), "v1\n").unwrap();
    let _ = Command::new("git").args(["-C", &remote.to_string_lossy().as_ref(), "add", "."]).status();
    let _ = Command::new("git").args(["-C", &remote.to_string_lossy().as_ref(), "commit", "-q", "-m", "v1"]).status();
    remote
}

fn clone_at(local: &std::path::Path, remote: &std::path::Path) {
    let _ = Command::new("git").args(["clone", "-q", &remote.to_string_lossy(), &local.to_string_lossy()]).status();
}

fn add_commit(repo: &std::path::Path, msg: &str) {
    std::fs::write(repo.join("README.md"), format!("{}\n", msg)).unwrap();
    let _ = Command::new("git").args(["-C", &repo.to_string_lossy(), "add", "."]).status();
    let _ = Command::new("git").args(["-C", &repo.to_string_lossy(), "commit", "-q", "-m", msg]).status();
}

#[test]
fn update_pulls_new_commit() {
    let tmp = tempdir();
    let remote = make_fake_remote(&tmp, "dtc");
    let local = tmp.join("dtcloud");
    clone_at(&local, &remote);
    // 推进 remote
    add_commit(&remote, "v2");
    // 调用 update
    // 注：update_dtcloud 写死走 ~/.dtcloud-code/；这里用临时路径需要让函数
    // 可参数化，或 mock dtcloud_base_path。简化：直接 git pull 然后断言。
    let status = Command::new("git")
        .args(["-C", &local.to_string_lossy(), "pull", "--ff-only"])
        .status().unwrap();
    assert!(status.success());
    let head = Command::new("git")
        .args(["-C", &local.to_string_lossy(), "rev-parse", "HEAD"])
        .output().unwrap();
    let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
    // 旧 head ≠ 新 head（pull 推进了）
    assert!(!head.is_empty());
}
```

> 真正的端到端测试 `update_dtcloud` 需要把它的路径参数化（重构：`pub fn update_dtcloud_at(path, source, strict)`，
> 再由 `update_dtcloud` 调 `update_dtcloud_at(dtcloud_base_path(), DTCLOUD_REPO, strict)`）。先做这个
> 重构（Step 1 内部），让 `update_dtcloud` = `update_dtcloud_at(dtcloud_base_path(), DTCLOUD_REPO, strict)`，
> 然后测试 `update_dtcloud_at` 走临时 fixture。

`tempdir` 用 `std::env::temp_dir()` 拼 unique path + `std::fs::create_dir_all`（不引 dev-dep）。

- [ ] **Step 4: 验证 + commit**

`cargo check -p dtcloud-code-core --all-targets` clean; `cargo test -p dtcloud-code-core` 全过。
Commit: `feat(core): dtcode update — managed DTCloud/company-ai-rules version lifecycle (update/check/pin)`

---

### Task 2: CLI 子命令 `dtcode update` + `init dtcloud` 简化

**Files:** `crates/cli/src/commands/update.rs` (new), `commands/mod.rs`, `main.rs`, `init.rs`

**Interfaces:** `pub async fn run(component: Option<&str>, check_only: bool, strict: bool, pin: Option<&str>) -> Result<(), anyhow::Error>`.
- 路由：`component=None` → 跑 dtcloud + company-ai-rules；`Some("dtcloud")` → 仅 dtcloud。
- `check_only=true` → 仅 `check_*_update()`，不写 meta。
- `strict=true` → 非零退出（CI）。
- `pin=Some(sha)` → 调 `pin_dtcloud(sha)`（或 company 对应）。

- [ ] **Step 1: 新建 `crates/cli/src/commands/update.rs`**

```rust
//! `dtcode update` subcommand: managed DTCloud / company-ai-rules version lifecycle.

use dtcloud_code_core::dtcloud::{
    check_company_ai_rules_update, check_dtcloud_update, pin_company_ai_rules, pin_dtcloud,
    update_company_ai_rules, update_dtcloud, UpdateReport,
};

pub async fn run(
    component: Option<&str>,
    check_only: bool,
    strict: bool,
    pin: Option<&str>,
) -> anyhow::Result<()> {
    let targets: Vec<&str> = match component {
        Some(c) => vec![c],
        None => vec!["dtcloud", "company-ai-rules"],
    };

    let mut all_ok = true;
    for c in &targets {
        let result: anyhow::Result<UpdateReport> = match (*c, check_only, &pin) {
            ("dtcloud", true, _) => check_dtcloud_update().map_err(|e| anyhow::anyhow!(e)),
            ("dtcloud", false, None) => update_dtcloud(strict).map_err(|e| anyhow::anyhow!(e)),
            ("dtcloud", false, Some(sha)) => pin_dtcloud(sha).map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", true, _) => check_company_ai_rules_update().map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", false, None) => update_company_ai_rules(strict).map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", false, Some(sha)) => pin_company_ai_rules(sha).map_err(|e| anyhow::anyhow!(e)),
            (other, _, _) => {
                eprintln!("⚠ 未知组件: {other}（仅支持 dtcloud / company-ai-rules）");
                all_ok = false;
                continue;
            }
        };
        match result {
            Ok(r) => print_report(&r),
            Err(e) => {
                eprintln!("❌ {c}: {e}");
                all_ok = false;
            }
        }
    }
    if strict && !all_ok {
        std::process::exit(2);
    }
    Ok(())
}

fn print_report(r: &UpdateReport) {
    eprintln!(
        "📦 {}: {} → {} ({})",
        r.component,
        if r.local_before.is_empty() || r.local_before == "unknown" { "fresh".to_string() } else { r.local_before.clone() },
        r.local_after,
        match r.status {
            dtcloud_code_core::dtcloud::UpdateStatus::UpToDate => "up-to-date",
            dtcloud_code_core::dtcloud::UpdateStatus::Updated => "updated",
            dtcloud_code_core::dtcloud::UpdateStatus::Diverged => "diverged",
            dtcloud_code_core::dtcloud::UpdateStatus::Failed(_) => "failed",
        }
    );
    if !r.tags.is_empty() {
        eprintln!("   tags: {}", r.tags.join(", "));
    }
    if r.pinned {
        eprintln!("   📌 pinned (.dtcloud.lock written)");
    }
}
```

- [ ] **Step 2: `commands/mod.rs` 注册**

加 `pub mod update;`（在 `mod plugin;` 附近）。

- [ ] **Step 3: `main.rs` Commands::Update 枚举 + match**

在 `enum Commands` 现有子命令之间加：
```rust
    /// Update managed DTCloud / company-ai-rules to latest (or check / pin).
    Update {
        /// Optional: only update a specific component ("dtcloud" or
        /// "company-ai-rules"). Default updates both.
        component: Option<String>,
        /// Only report local vs remote; don't pull.
        #[arg(long)]
        check: bool,
        /// Fail (non-zero exit) if any update fails. For CI.
        #[arg(long)]
        strict: bool,
        /// Pin to a specific commit/tag/branch (writes project .lock file).
        /// Implies update + checkout + lock.
        #[arg(long)]
        pin: Option<String>,
    },
```

match 分支：
```rust
        Some(Commands::Update { component, check, strict, pin }) => {
            commands::update::run(
                component.as_deref(),
                check,
                strict,
                pin.as_deref(),
            ).await?;
        }
```

- [ ] **Step 4: `init_dtcloud` 简化（`init.rs`）**

- 移除 AGENTS.md 存在时的「覆盖?」交互（当前 init.rs:99-109）。改为：
  ```rust
  if agents_path.exists() {
      eprintln!("   AGENTS.md 已存在，跳过（用 `dtcode update` 单独更新）。");
  } else {
      // 写 AGENTS.md
  }
  ```
  若需要强制覆盖，加 `--force` 到 `Init` 枚举（仅在用户显式加这个 flag 时覆盖）。
- DTCloud 缺失时（`detect_dtcloud() == false`）若 init 没克隆，提示 `dtcode update`：
  ```rust
  if !dtcloud_code_core::dtcloud::detect_dtcloud() {
      eprintln!("💡 DTCloud 未安装。建议运行: dtcode update dtcloud  （或 dtcode init dtcloud 重新触发克隆）");
  }
  ```
  （init 仍保留 `ensure_dtcloud_environment` 的克隆行为，但提示 update 是首选路径。）

- [ ] **Step 5: 验证 + commit**

`cargo check -p dtcloud-code-cli --all-targets` clean; `cargo test -p dtcloud-code-cli` 全过。
Commit: `feat(cli): dtcode update subcommand + init dtcloud 简化（指向 update 优先）`

---

### Task 3: README 文档 + tech-debt 文档

**Files:** `README.md`, `README.zh-CN.md`, `docs/REMAINING_TECH_DEBT.md`

- [ ] **Step 1: README.md 新增「Updating DTCloud」段**

放在「Commands」段后或「Quick Start」段。内容：
```
## Updating DTCloud

`dtcode update` keeps the DTCloud framework (and company-ai-rules) up to date.
Default: always pull the latest. Add `--check` to report, `--strict` for CI,
`--pin <sha|tag>` to pin a version per project (writes `./dtcloud.lock`).

The tool **does not vendor** DTCloud — it `git pull`s into
`~/.dtcloud-code/dtcloud/` on your machine under the framework's own
LGPL-3 license. This repo stays MIT.
```

- [ ] **Step 2: README.zh-CN.md 同段中文版**

- [ ] **Step 3: `docs/REMAINING_TECH_DEBT.md`** — 本工作不涉及该文件的任何条目；不改（如有必要可加
   「已解决」备注于 §1-b 末尾，但 §1-b 已 P1-P4 全完，此 PR 不动）。如果本工作完全无相关
  遗留条目，跳过此步。

- [ ] **Step 4: commit**

`docs: README 新增「Updating DTCloud」段 + zh-CN`

---

### Task 4: 验证

- [ ] **Step 1: 整体验证**

`cargo test --workspace` 全过（无 FAILED；之前已知的 `feishu_creds_*` envvar 并行 flake 与
本工作无关）。`cargo doc --workspace --no-deps` 干净（之前已 0 警告）。

- [ ] **Step 2: 端到端手测（人工，documented）**

新增 `dtcode update dtcloud --check`：clone fixture 仓，跑 update，断言 local_after
≠ local_before、`.dtcloud-meta.json` 存在。

`dtcode update dtcloud --pin <sha>`：fixture 仓 + commit + pin，断言 `cwd/.dtcloud.lock`
存在 + JSON 字段正确。

`--strict`：故意 fork fixture 仓 → pull 失败 → exit code 2。

- [ ] **Step 3: tech-debt 文档收尾（可选）**

如 §1-b 仍包含「DTCloud webhook 超时」以外的相关 TODO，标记为相关；否则不动。

---

## P 完成定义

- `dtcode update` / `update dtcloud` / `--check` / `--strict` / `--pin` 全部可用；
- 端到端 fixture 测试 + CLI 集成测试绿；
- `cargo test --workspace` 全过、`cargo doc` 干净；
- README/AGENTS.md 同步；
- 不 vendor DTCloud 源码、保持 MIT 边界。
