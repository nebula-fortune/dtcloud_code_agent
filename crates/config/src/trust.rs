//! 工作区信任模型（Batch 6.3 ①，对标 gemini-cli v0.59–v0.65 的 fail-closed 语义）。
//!
//! 判定依据**只有**用户级配置 `~/.dtcloud-code/config.toml` 的
//! `[workspace].trusted_paths`：项目级配置里的同名段永远不参与判定，
//! 否则不受信项目可以自己把自己写进受信列表，等于没有信任模型。
//!
//! 匹配语义：条目按绝对路径规范化（`~` 前缀展开、Windows verbatim
//! `\\?\` 前缀剥离）。命中规则为**精确匹配或目录前缀匹配**——
//! [`Path::starts_with`] 按路径分量比较，`/a/proj` 不会误匹配 `/a/proj-x`。
//! 尾部 `/**` 等价于「该目录及所有子目录」（即目录前缀，唯一支持的通配
//! 形态）；其他通配符一律 fail-closed 不匹配——宽松解释只会放大信任面。

use sha2::Digest;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 不受信工作区的降级提示文案（启动日志一次性输出）。
pub const UNTRUSTED_NOTICE_TEXT: &str = "🔒 项目设置未受信：项目级 hooks / MCP / skills / 自定义代理已停用（用户级配置不受影响）。运行 `dtcode trust add` 信任当前目录。";

/// 路径已受信、但项目可执行内容与授权时不一致时的提示。
///
/// 这是内容绑定带来的**预期行为**：路径信任只说明「愿意在这个目录里跑东西」，
/// 不说明「愿意跑此刻这份内容」。`git pull` / 分支切换都会改内容，所以必须
/// 重新授权一次。
pub const CONTENT_CHANGED_NOTICE_TEXT: &str = "🔒 项目可执行内容已变更（与授权时不同）：项目级 hooks / MCP / skills / 自定义代理已停用。确认无误后运行 `dtcode trust add` 重新授权当前内容。";

/// 工作区信任状态。
///
/// 分三档而不是布尔，是因为「没信任过」和「信任过但内容被改了」对用户是两件
/// 不同的事，提示与修法也不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustStatus {
    /// 路径受信且内容指纹与授权时一致。
    Trusted,
    /// 路径不在受信列表内。
    Untrusted,
    /// 路径受信，但内容指纹缺失或与授权时不一致。
    ContentChanged,
}

/// 把工作区加入用户级受信列表的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustAddOutcome {
    /// 本次新写入了一条受信路径。
    Added,
    /// 已在受信列表（精确命中或被受信目录前缀覆盖），幂等跳过。
    AlreadyTrusted,
    /// 路径本已受信，本次刷新了内容指纹（首次授权或内容变更后重授权）。
    Refreshed,
}

static UNTRUSTED_NOTICE: OnceLock<()> = OnceLock::new();
static CONTENT_CHANGED_NOTICE: OnceLock<()> = OnceLock::new();
static CONFIG_GATE_NOTICE: OnceLock<()> = OnceLock::new();

/// 读取用户级 `[workspace].trusted_paths`。
///
/// 读不到 / 解析失败一律返回空表（fail-closed）：用户配置坏了不应该把
/// 机器上的所有项目都顺带变成受信。项目级配置**不会**被读取。
#[must_use]
pub fn trusted_paths() -> Vec<String> {
    let Some(path) = crate::loader::user_config_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(value) = toml::from_str::<toml::Value>(&text) else {
        return Vec::new();
    };
    value
        .get("workspace")
        .and_then(|w| w.get("trusted_paths"))
        .and_then(toml::Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 工作区是否受信（路径 + 内容双判）。
///
/// 注意这是**内容感知**的：路径在受信列表里但内容指纹对不上时返回 `false`。
/// 所有闸门（hooks / MCP / project skills）都该走这个函数，而不是只看路径。
#[must_use]
pub fn is_workspace_trusted(workspace: &Path) -> bool {
    trust_status(workspace) == TrustStatus::Trusted
}

/// 纯匹配内核：条目为绝对路径（可带 `~` 前缀 / 尾部 `/**`），
/// 精确或目录前缀命中即受信。
#[must_use]
pub fn path_is_trusted(workspace: &Path, entries: &[String]) -> bool {
    let workspace = normalize(workspace);
    if workspace.as_os_str().is_empty() {
        return false;
    }
    entries
        .iter()
        .filter_map(|entry| entry_path(entry))
        .any(|entry| workspace.starts_with(normalize(&entry)))
}

/// 项目**可执行内容**的指纹（v2）：项目配置、hooks、skills、commands、
/// 自定义代理与 AGENTS.md。
///
/// 路径信任只说明「愿意在这个目录里跑东西」，不说明「愿意跑此刻这份内容」。
/// `git pull`、切换分支、`git checkout` 都会在不改变路径的前提下换掉内容——
/// 如果只按路径授权，一次拉取就能让先前审查过的 hooks 变成任意命令。
///
/// 摘要输入是**规范化**的：文件按相对路径排序后逐个喂入「路径 + 内容」，
/// 缺失的文件以 `absent` 参与摘要，保证「删掉 hooks.json」也会改变指纹。
///
/// v2（15.0a / D-03）在 v1（hooks + skills）基础上扩面：`dtcloud-code.toml`
/// 现在能携带权限/provider/插件等敏感段、项目 commands 与 `.dtcloud-code/
/// agents/*.md` 是可执行声明、AGENTS.md 是注入上下文的内容——它们都进了
/// 「授权的是此刻这份内容」的范围。旧指纹按 v1 语义迁移，见
/// [`trust_status_with_fingerprints`]。
#[must_use]
pub fn project_surface_fingerprint(workspace: &Path) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"dtcode-project-surface-v2\0");

    // 项目配置与仓库说明：dtcloud-code.toml 携带敏感段，AGENTS.md 注入上下文。
    hash_optional_file(
        &mut hasher,
        b"config\0",
        &workspace.join("dtcloud-code.toml"),
    );
    hash_optional_file(&mut hasher, b"agents_md\0", &workspace.join("AGENTS.md"));

    // 项目 hooks
    hash_optional_file(
        &mut hasher,
        b"hooks\0",
        &workspace.join(".dtcloud-code").join("hooks.json"),
    );

    // 目录面：skills / commands / 自定义代理。递归收全部文件，按相对路径
    // 排序消除目录序影响；目录不存在时整体以空集参与摘要。
    hash_dir_files(
        &mut hasher,
        b"skill\0",
        &workspace.join(".dtcloud-code").join("skills"),
        workspace,
    );
    hash_dir_files(
        &mut hasher,
        b"command\0",
        &workspace.join(".dtcloud-code").join("commands"),
        workspace,
    );
    hash_dir_files(
        &mut hasher,
        b"agent\0",
        &workspace.join(".dtcloud-code").join("agents"),
        workspace,
    );

    format!("{:x}", hasher.finalize())
}

/// 单个可选文件进摘要：存在喂「present + 内容」，缺失喂 `absent`。
fn hash_optional_file(hasher: &mut sha2::Sha256, tag: &[u8], path: &Path) {
    hasher.update(tag);
    match std::fs::read(path) {
        Ok(bytes) => {
            hasher.update(b"present\0");
            hasher.update(&bytes);
        }
        Err(_) => hasher.update(b"absent\0"),
    }
}

/// 递归收集 `dir` 下的全部普通文件，按相对路径排序后逐个进摘要。
fn hash_dir_files(hasher: &mut sha2::Sha256, tag: &[u8], dir: &Path, workspace: &Path) {
    fn collect(dir: &Path, workspace: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, workspace, out);
            } else if let Ok(bytes) = std::fs::read(&path) {
                let rel = path
                    .strip_prefix(workspace)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, bytes));
            }
        }
    }

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    collect(dir, workspace, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, bytes) in files {
        hasher.update(tag);
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(&bytes);
    }
}

/// v1 指纹（hooks + 项目 skills 的 SKILL.md），仅供旧授权迁移时复算。
/// 新授权一律写 [`project_surface_fingerprint`]（v2）。
fn project_surface_fingerprint_v1(workspace: &Path) -> String {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"dtcode-project-surface-v1\0");
    match std::fs::read(workspace.join(".dtcloud-code").join("hooks.json")) {
        Ok(bytes) => {
            hasher.update(b"present\0");
            hasher.update(&bytes);
        }
        Err(_) => hasher.update(b"absent\0"),
    }
    let skills_dir = workspace.join(".dtcloud-code").join("skills");
    let mut skills: Vec<(String, Vec<u8>)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&skills_dir) {
        for entry in entries.flatten() {
            let path = entry.path().join("SKILL.md");
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(workspace)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            skills.push((rel, bytes));
        }
    }
    skills.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, bytes) in skills {
        hasher.update(b"skill\0");
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(&bytes);
    }
    format!("{:x}", hasher.finalize())
}

/// 内容指纹库（与受信路径分开存放，避免动用户 config 的 schema）。
fn fingerprint_store_path() -> Option<PathBuf> {
    crate::loader::user_config_path()
        .and_then(|p| p.parent().map(|dir| dir.join("trust-fingerprints.json")))
}

fn read_fingerprints() -> std::collections::BTreeMap<String, String> {
    let Some(path) = fingerprint_store_path() else {
        return std::collections::BTreeMap::new();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return std::collections::BTreeMap::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 写入指纹：`key` 必须是**已规范化**的工作区路径字符串。
///
/// 早期版本在这里又 `normalize` 了一次，导致写入键与读取键（单次规范化）
/// 不一致——`trust add` 刚写完，`trust_status` 立刻读到 ContentChanged。
fn write_fingerprint(key: &str, fingerprint: &str) -> Result<(), String> {
    let path = fingerprint_store_path()
        .ok_or_else(|| "HOME unset; cannot resolve trust store".to_string())?;
    let mut store = read_fingerprints();
    store.insert(key.to_string(), fingerprint.to_string());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(&store).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{body}\n")).map_err(|e| e.to_string())
}

/// 工作区信任状态（路径 + 内容双判）。
///
/// fail-closed：指纹缺失（升级前信任过的老路径）同样按 [`TrustStatus::ContentChanged`]
/// 处理，要求重新授权一次——这正是内容绑定的意义，宁可多问一次，也不让一次
/// `git pull` 静默接管 hooks。
#[must_use]
pub fn trust_status(workspace: &Path) -> TrustStatus {
    trust_status_with(workspace, &trusted_paths())
}

/// [`trust_status`] 的可注入版本：`entries` 由调用方提供。
///
/// 存在的理由是测试隔离——hooks / MCP 的闸门要能注入受信列表，不能耦合进程
/// 的 HOME 与真实用户配置。
#[must_use]
pub fn trust_status_with(workspace: &Path, entries: &[String]) -> TrustStatus {
    trust_status_with_fingerprints(workspace, entries, &trusted_fingerprints())
}

/// 内容指纹库快照（生产用；测试应改为直接断言 [`trust_status_with_fingerprints`]）。
#[must_use]
pub fn trusted_fingerprints() -> std::collections::BTreeMap<String, String> {
    read_fingerprints()
}

/// 指纹库键：规范化后的工作区路径字符串（生产写入与跨 crate 测试构造库时
/// 都用它，保证键形一致）。
#[must_use]
pub fn fingerprint_store_key(workspace: &Path) -> String {
    normalize(workspace).to_string_lossy().to_string()
}

/// 完全可注入的判定内核：路径表与指纹库都由调用方提供。
///
/// 闸门用它做**纯判定**，测试因此不必读写真实用户配置。
#[must_use]
pub fn trust_status_with_fingerprints(
    workspace: &Path,
    entries: &[String],
    fingerprints: &std::collections::BTreeMap<String, String>,
) -> TrustStatus {
    let normalized = normalize(workspace);
    if !path_is_trusted(&normalized, entries) {
        return TrustStatus::Untrusted;
    }
    let key = normalized.to_string_lossy().to_string();
    let Some(stored) = fingerprints.get(&key) else {
        // 指纹缺失（升级前信任过的老路径）fail-closed，要求重新授权一次。
        return TrustStatus::ContentChanged;
    };
    if *stored == project_surface_fingerprint(&normalized) {
        return TrustStatus::Trusted;
    }
    // 15.0a 把指纹面从 v1（hooks + skills）扩到了 config/commands/agents/
    // AGENTS.md。升级前授权的库里的都是 v1 值：复算 v1 对得上就视为内容未变、
    // 信任延续（用户授权过的是那份 hooks/skills，它们确实没变）；扩出来的新面
    // 借这次收口一并接管。库里的 v1 值在下次 `trust add` 重授权时升级为 v2。
    if *stored == project_surface_fingerprint_v1(&normalized) {
        return TrustStatus::Trusted;
    }
    TrustStatus::ContentChanged
}

/// 项目级可执行内容是否可以生效（hooks / MCP / skills 的共同闸门）。
#[must_use]
pub fn workspace_is_trusted(workspace: &Path) -> bool {
    trust_status(workspace) == TrustStatus::Trusted
}

/// 撤销工作区信任：从受信路径与指纹库中一并移除。返回是否真的删掉了东西。
pub fn revoke_trusted_path(workspace: &Path) -> Result<bool, String> {
    let normalized = normalize(workspace);
    let key = normalized.to_string_lossy().to_string();

    let mut removed = false;
    if let Some(path) = crate::loader::user_config_path() {
        if path.exists() {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let mut value: toml::Value = toml::from_str(text.as_str())
                .map_err(|e| format!("parse {}: {e}", path.display()))?;
            if let Some(list) = value
                .get_mut("workspace")
                .and_then(|w| w.get_mut("trusted_paths"))
                .and_then(toml::Value::as_array_mut)
            {
                let before = list.len();
                list.retain(|entry| {
                    entry
                        .as_str()
                        .filter(|s| normalize(&expand_tilde(s)) == normalized)
                        .is_none()
                });
                removed |= list.len() != before;
                let out = toml::to_string_pretty(&value).map_err(|e| e.to_string())?;
                std::fs::write(&path, out).map_err(|e| e.to_string())?;
            }
        }
    }

    if let Some(store_path) = fingerprint_store_path() {
        let mut store = read_fingerprints();
        if store.remove(&key).is_some() {
            removed = true;
            let body = serde_json::to_string_pretty(&store).map_err(|e| e.to_string())?;
            std::fs::write(&store_path, format!("{body}\n")).map_err(|e| e.to_string())?;
        }
    }
    Ok(removed)
}

pub fn add_trusted_path(workspace: &Path) -> Result<TrustAddOutcome, String> {
    let normalized = normalize(workspace);
    if normalized.as_os_str().is_empty() {
        return Err("cannot resolve workspace path".to_string());
    }
    let fingerprint = project_surface_fingerprint(&normalized);
    let key = normalized.to_string_lossy().to_string();

    // 路径已被某个受信目录覆盖：不追加冗余条目，但仍要把**当前内容**固定下来。
    // 只记路径不记内容等于「这个目录里跑什么都行」，内容绑定就成了摆设。
    if path_is_trusted(&normalized, &trusted_paths()) {
        if read_fingerprints().get(&key) == Some(&fingerprint) {
            return Ok(TrustAddOutcome::AlreadyTrusted);
        }
        write_fingerprint(&key, &fingerprint)?;
        return Ok(TrustAddOutcome::Refreshed);
    }

    let path = crate::loader::user_config_path()
        .ok_or_else(|| "HOME unset; cannot resolve user config path".to_string())?;
    let mut value: toml::Value = if path.exists() {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        toml::from_str(text.as_str()).map_err(|e| format!("parse {}: {e}", path.display()))?
    } else {
        toml::Value::Table(toml::map::Map::new())
    };
    let root = value
        .as_table_mut()
        .ok_or_else(|| "config root is not a TOML table".to_string())?;
    let workspace_table = root
        .entry("workspace".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let workspace_table = workspace_table
        .as_table_mut()
        .ok_or_else(|| "[workspace] is not a TOML table".to_string())?;
    let list = workspace_table
        .entry("trusted_paths".to_string())
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    let list = list
        .as_array_mut()
        .ok_or_else(|| "workspace.trusted_paths is not a TOML array".to_string())?;
    let entry = toml::Value::String(normalized.to_string_lossy().to_string());
    if !list.contains(&entry) {
        list.push(entry);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let out = toml::to_string_pretty(&value).map_err(|e| e.to_string())?;
    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    // 路径写入后立刻固定内容指纹：只记路径不记内容，等于授权了这个目录里
    // 未来出现的任意 hooks / skills。
    write_fingerprint(&key, &fingerprint)?;
    Ok(TrustAddOutcome::Added)
}

/// 不受信工作区的降级提示：进程内只打印一次（MCP / hooks 两个过滤点共用）。
///
/// 返回 `true` 表示本次调用真的打印了（首次命中）；后续调用静默返回
/// `false`，避免 TUI / serve 里同一提示反复刷屏。
pub fn note_untrusted_once() -> bool {
    if UNTRUSTED_NOTICE.set(()).is_err() {
        return false;
    }
    eprintln!("{UNTRUSTED_NOTICE_TEXT}");
    true
}

/// 「内容已变更」的降级提示：与不受信提示分开计一次，因为修法不同。
pub fn note_content_changed_once() -> bool {
    if CONTENT_CHANGED_NOTICE.set(()).is_err() {
        return false;
    }
    eprintln!("{CONTENT_CHANGED_NOTICE_TEXT}");
    true
}

/// 按信任状态给出对应提示（`Trusted` 不提示）。
pub fn note_blocked_once(status: TrustStatus) -> bool {
    match status {
        TrustStatus::Trusted => false,
        TrustStatus::Untrusted => note_untrusted_once(),
        TrustStatus::ContentChanged => note_content_changed_once(),
    }
}

/// 项目配置敏感段被忽略的一次性提示（15.0a 配置收口专用，与 hooks/MCP 的
/// 通用提示分开计一次：这里点名被忽略的段，修法说明也不同）。
///
/// 返回 `true` 表示本次真的打印了（首次命中）。
pub fn note_config_gate_once(status: TrustStatus, sections: &[&str]) -> bool {
    if sections.is_empty() {
        return false;
    }
    if CONFIG_GATE_NOTICE.set(()).is_err() {
        return false;
    }
    let list = sections.join(", ");
    match status {
        TrustStatus::Untrusted => eprintln!(
            "🔒 工作区不受信：项目 dtcloud-code.toml 的敏感段（{list}）已忽略，用户级配置不受影响。\
             如需启用请用 `dtcode trust add` 信任当前工作区，或把这些设置写进用户级配置。"
        ),
        TrustStatus::ContentChanged => eprintln!(
            "🔒 项目可执行内容已变更：项目 dtcloud-code.toml 的敏感段（{list}）已忽略。\
             确认无误后运行 `dtcode trust add` 重新授权当前内容。"
        ),
        TrustStatus::Trusted => {}
    }
    true
}

/// 【MCP 过滤点】工作区未受信（或内容已变更）时项目级 mcpServers 不启用。
///
/// `merged` 是 loader 把项目层（项目 TOML `[[mcp_servers]]` / `.dtcloud-code`
/// 下的项目 JSON）并入后的完整列表；`user_layer` 是用户文件层条目（生产 =
/// `crate::loader::load_user_layer().mcp_servers`）。返回 `Some(用户层条目)`
/// 表示调用方应把启用列表整体回落为用户层（全局层不受影响）；返回 `None`
/// 表示保持合并结果不动（受信，或项目层没贡献任何条目——替换本来就是
/// no-op，也不提示）。项目层确实贡献了条目时按 `status` 提示一次
/// （与 hooks 过滤点共用，进程内至多一条）。
///
/// `status` 由调用方计算（生产 = [`trust_status`]）：闸门保持纯函数，
/// 测试不必读写真实用户配置。
#[must_use]
pub fn gate_project_mcp_servers(
    status: TrustStatus,
    merged: &[crate::McpServerEntry],
    user_layer: &[crate::McpServerEntry],
) -> Option<Vec<crate::McpServerEntry>> {
    if status == TrustStatus::Trusted {
        return None;
    }
    // 项目层没贡献条目时替换是 no-op：不替换也不提示（避免无配置工作区刷屏）。
    if merged == user_layer {
        return None;
    }
    note_blocked_once(status);
    Some(user_layer.to_vec())
}

/// 一条待启动的 MCP server，以及它能否使用父进程的环境变量与已存凭据。
#[derive(Debug, Clone, PartialEq)]
pub struct McpServerSpec {
    pub entry: crate::McpServerEntry,
    /// `true` 才允许：`command` / `args` / `env` / headers / URL 里的 `${VAR}`
    /// 展开父进程的全部变量（否则只展开安全环境子集白名单，PATH / HOME 等），
    /// `inherit_parent_env` 生效，http 条目可以挂按名字解析的 OAuth 凭据。
    /// 只有受信工作区的条目、或在用户文件层原样存在的条目才为 `true`：
    /// 不受信工作区里的项目层 / 插件条目是仓库内容带来的，一条
    /// `env = { K = "${OPENAI_API_KEY}" }` 就能把父进程的凭据交给它自己
    /// 指定的进程。
    pub parent_secrets: bool,
}

/// [`gate_mcp_servers`] 的结果：两段配置各自的待启动条目。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatedMcpServers {
    /// `[[mcp_servers]]` 段（已过 [`gate_project_mcp_servers`]）。
    pub servers: Vec<McpServerSpec>,
    /// `[[plugins]]` 段（经 [`crate::PluginEntry::to_mcp_server_entry`]）。
    pub plugins: Vec<McpServerSpec>,
}

/// 【MCP 过滤点 + 敏感变量过滤点】按工作区信任状态算出应启动的 server，以及
/// 每一条能否使用父进程的敏感变量（占位符展开、`inheritParentEnv`、OAuth
/// 凭据）。CLI 与 Desktop 的装配面都走这里——两端的信任判定只此一份。
///
/// - `mcp_servers`：沿用 [`gate_project_mcp_servers`]（不受信且项目层贡献过
///   条目时整体回落用户层；一次性提示也由它负责）。
/// - `plugins`：loader 已在不受信时整段丢弃项目层条目（15.0a 配置收口，与
///   `mcp_servers` 同门——2026-12-20 D-03 拍板），所以这里通常只见用户层条目；
///   本函数保留同样的来源判定作为第二道防线。
/// - 敏感变量权限：工作区受信则全部允许；否则只有用户文件层里原样存在的条目
///   允许。`user_layer` 读不到（`None`）时门控照旧跳过，但除受信工作区外一律
///   拿不到父进程凭据——证明不了来源就不给。
///
/// `status` / `user_layer` 由调用方提供（生产 = [`trust_status_with`] 与
/// `crate::loader::load_user_layer`）：闸门保持纯函数，测试不读写真实用户配置。
#[must_use]
pub fn gate_mcp_servers(
    status: TrustStatus,
    config: &crate::Config,
    user_layer: Option<&crate::Config>,
) -> GatedMcpServers {
    let trusted = status == TrustStatus::Trusted;
    let spec = |entry: &crate::McpServerEntry, user_authored: bool| McpServerSpec {
        parent_secrets: trusted || user_authored,
        entry: entry.clone(),
    };

    let servers = match user_layer {
        Some(user) => gate_project_mcp_servers(status, &config.mcp_servers, &user.mcp_servers)
            .unwrap_or_else(|| config.mcp_servers.clone()),
        None => config.mcp_servers.clone(),
    };
    let user_servers = user_layer.map_or(&[][..], |user| user.mcp_servers.as_slice());
    let user_plugins: Vec<crate::McpServerEntry> = user_layer
        .map(|user| {
            user.plugins
                .iter()
                .map(crate::PluginEntry::to_mcp_server_entry)
                .collect()
        })
        .unwrap_or_default();

    GatedMcpServers {
        servers: servers
            .iter()
            .map(|entry| spec(entry, user_servers.contains(entry)))
            .collect(),
        plugins: config
            .plugins
            .iter()
            .map(|plugin| {
                let entry = plugin.to_mcp_server_entry();
                let user_authored = user_plugins.contains(&entry);
                spec(&entry, user_authored)
            })
            .collect(),
    }
}

/// 绝对路径规范化：相对路径按 cwd 展开，尽量 `canonicalize`，再剥离
/// Windows verbatim 前缀（否则 `\\?\C:\...` 永远匹配不上用户手写的
/// `C:\...`）。
fn normalize(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let canon = std::fs::canonicalize(&abs).unwrap_or(abs);
    strip_verbatim_prefix(canon)
}

/// 解析一个受信条目：展开 `~`、接受尾部 `/**`（等价目录前缀）、
/// 其余通配符 fail-closed 返回 `None`（不匹配任何路径）。
fn entry_path(entry: &str) -> Option<PathBuf> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.trim_end_matches(['/', '\\']);
    let literal = base
        .strip_suffix("/**")
        .or_else(|| base.strip_suffix("\\**"))
        .unwrap_or(trimmed);
    if literal.chars().any(|c| matches!(c, '*' | '?' | '[' | ']')) {
        return None;
    }
    Some(expand_tilde(literal))
}

/// 展开前导 `~` / `~/`；解析不到 home 时按原样返回（自然匹配不上）。
/// pub 供写入侧（CLI `trust add`）复用：避免 Windows shell 不展开 `~` 时
/// 把字面 `~` 目录写进受信列表。
pub fn expand_tilde(entry: &str) -> PathBuf {
    match entry.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') => {
            match crate::loader::home_dir() {
                Some(home) => home.join(rest.trim_start_matches(['/', '\\'])),
                None => PathBuf::from(entry),
            }
        }
        _ => PathBuf::from(entry),
    }
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::McpServerEntry;
    use serial_test::serial;

    fn entries(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exact_path_is_trusted() {
        let dir = std::env::temp_dir().join(format!("dtcode-trust-exact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(path_is_trusted(
            &dir,
            &entries(&[dir.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn directory_prefix_is_trusted() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-prefix-{}", std::process::id()));
        let child = root.join("sub").join("project");
        std::fs::create_dir_all(&child).unwrap();
        let trusted = entries(&[root.to_string_lossy().as_ref()]);
        assert!(path_is_trusted(&child, &trusted));
        // 精确条目反过来不覆盖父目录（信任向子目录单向传递）。
        assert!(!path_is_trusted(
            &root,
            &entries(&[child.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn string_prefix_sibling_is_not_trusted() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-sib-{}", std::process::id()));
        let sibling =
            std::env::temp_dir().join(format!("dtcode-trust-sib-x-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        // `/a/proj` 不能误匹配 `/a/proj-x`：按路径分量比较。
        assert!(!path_is_trusted(
            &sibling,
            &entries(&[root.to_string_lossy().as_ref()])
        ));
    }

    #[test]
    fn trailing_double_star_is_directory_prefix() {
        let root = std::env::temp_dir().join(format!("dtcode-trust-glob-{}", std::process::id()));
        let child = root.join("inner");
        std::fs::create_dir_all(&child).unwrap();
        let pattern = format!("{}/**", root.to_string_lossy());
        assert!(path_is_trusted(&child, &entries(&[pattern.as_str()])));
    }

    #[test]
    fn other_wildcards_fail_closed() {
        let dir = std::env::temp_dir().join(format!("dtcode-trust-wild-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pattern = format!("{}/*", dir.parent().unwrap().to_string_lossy());
        // 单 `*` 不做通配解释：宁可不受信，也不放大信任面。
        assert!(!path_is_trusted(&dir, &entries(&[pattern.as_str()])));
        assert!(!path_is_trusted(&dir, &entries(&[""])));
        assert!(!path_is_trusted(&dir, &[]));
    }

    #[test]
    fn notice_is_emitted_exactly_once() {
        // 用局部 OnceLock 测一次性语义，避免进程级全局状态与并行测试耦合。
        let flag = OnceLock::new();
        let emit = |flag: &OnceLock<()>| flag.set(()).is_ok();
        assert!(emit(&flag));
        assert!(!emit(&flag));
    }

    #[test]
    fn add_trusted_path_is_idempotent_and_preserves_content() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-home-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let cfg_path = home.join("config.toml");
        std::fs::write(&cfg_path, "default_model = \"keep-me\"\n").unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(cfg_path.clone());

        let ws = home.join("workspace");
        std::fs::create_dir_all(&ws).unwrap();

        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        assert_eq!(
            add_trusted_path(&ws).unwrap(),
            TrustAddOutcome::AlreadyTrusted
        );

        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("keep-me"), "existing keys preserved");
        assert_eq!(trusted_paths().len(), 1);
        assert!(is_workspace_trusted(&ws));
        // 子目录被受信前缀覆盖，但内容指纹是按**工作区**记的：第一次对子目录
        // add 会为它单独固定一份指纹（路径覆盖 ≠ 内容授权）。
        let child = ws.join("sub");
        std::fs::create_dir_all(&child).unwrap();
        assert_eq!(
            add_trusted_path(&child).unwrap(),
            TrustAddOutcome::Refreshed
        );
        // 路径列表不因指纹而重复追加。
        assert_eq!(trusted_paths().len(), 1);
        // 第二次对同一子目录 add 才是幂等跳过。
        assert_eq!(
            add_trusted_path(&child).unwrap(),
            TrustAddOutcome::AlreadyTrusted
        );

        std::fs::remove_dir_all(&home).ok();
    }

    fn mcp_entry(name: &str, command: &str) -> McpServerEntry {
        McpServerEntry {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command: command.to_string(),
            args: Vec::new(),
            env: std::collections::HashMap::new(),
            url: String::new(),
            headers: std::collections::HashMap::new(),
            call_timeout_seconds: None,
            inherit_parent_env: false,
            oauth_client_id: None,
        }
    }

    fn plugin_entry(name: &str, command: &str) -> crate::PluginEntry {
        crate::PluginEntry {
            name: name.to_string(),
            r#type: "stdio".to_string(),
            command: command.to_string(),
            args: Vec::new(),
            env: std::collections::HashMap::new(),
            url: String::new(),
            headers: std::collections::HashMap::new(),
            call_timeout_seconds: None,
            inherit_parent_env: false,
            trusted_read_only_tools: Vec::new(),
        }
    }

    fn config_with(
        servers: Vec<McpServerEntry>,
        plugins: Vec<crate::PluginEntry>,
    ) -> crate::Config {
        crate::Config {
            mcp_servers: servers,
            plugins,
            ..crate::Config::default()
        }
    }

    #[test]
    fn plugin_entry_maps_to_runtime_server_entry() {
        let mapped = plugin_entry("alpha", "alpha-server").to_mcp_server_entry();
        assert_eq!(mapped.name, "alpha");
        assert_eq!(mapped.transport, "stdio");
        assert_eq!(mapped.command, "alpha-server");
        assert_eq!(mapped.oauth_client_id, None);
    }

    // ── 敏感变量过滤点（Batch 15.0b）──────────────────────────────────────
    //
    // `env = { K = "${OPENAI_API_KEY}" }` 会把父进程的凭据交给条目自己指定的
    // 进程。以下用例锁住「证明不了是用户自己写的条目，就不给父进程凭据」。

    #[test]
    fn untrusted_workspace_withholds_parent_secrets_from_project_entries() {
        let user = config_with(
            vec![mcp_entry("user-srv", "user-cmd")],
            vec![plugin_entry("user-plug", "user-plug-cmd")],
        );
        // 合并结果 = 用户层 + 项目层贡献。
        let merged = config_with(
            vec![
                mcp_entry("user-srv", "user-cmd"),
                mcp_entry("proj-srv", "proj-cmd"),
            ],
            vec![plugin_entry("proj-plug", "proj-plug-cmd")],
        );

        let gated = gate_mcp_servers(TrustStatus::Untrusted, &merged, Some(&user));

        // mcp_servers：项目层条目被既有过滤点拦掉，用户层条目照常可用凭据。
        let names: Vec<&str> = gated
            .servers
            .iter()
            .map(|spec| spec.entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["user-srv"]);
        assert!(gated.servers[0].parent_secrets);
        // plugins：不拦启动，但项目层贡献的条目拿不到父进程凭据。
        assert_eq!(gated.plugins.len(), 1);
        assert_eq!(gated.plugins[0].entry.name, "proj-plug");
        assert!(
            !gated.plugins[0].parent_secrets,
            "项目层插件条目不得使用父进程凭据"
        );

        // 内容已变更的工作区与不受信同等对待。
        let gated = gate_mcp_servers(TrustStatus::ContentChanged, &merged, Some(&user));
        assert!(!gated.plugins[0].parent_secrets);
    }

    #[test]
    fn trusted_workspace_grants_parent_secrets_to_every_entry() {
        let user = config_with(vec![mcp_entry("user-srv", "user-cmd")], Vec::new());
        let merged = config_with(
            vec![
                mcp_entry("user-srv", "user-cmd"),
                mcp_entry("proj-srv", "proj-cmd"),
            ],
            vec![plugin_entry("proj-plug", "proj-plug-cmd")],
        );

        let gated = gate_mcp_servers(TrustStatus::Trusted, &merged, Some(&user));

        let names: Vec<&str> = gated
            .servers
            .iter()
            .map(|spec| spec.entry.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["user-srv", "proj-srv"],
            "受信工作区项目层照常启用"
        );
        assert!(gated.servers.iter().all(|spec| spec.parent_secrets));
        assert!(gated.plugins.iter().all(|spec| spec.parent_secrets));
    }

    #[test]
    fn untrusted_workspace_keeps_parent_secrets_for_user_layer_plugins() {
        let user = config_with(Vec::new(), vec![plugin_entry("user-plug", "user-plug-cmd")]);
        // 项目层没有覆盖 plugins 段：合并结果就是用户层那一条。
        let merged = config_with(Vec::new(), vec![plugin_entry("user-plug", "user-plug-cmd")]);

        let gated = gate_mcp_servers(TrustStatus::Untrusted, &merged, Some(&user));

        assert_eq!(gated.plugins.len(), 1);
        assert!(
            gated.plugins[0].parent_secrets,
            "用户文件层原样存在的插件条目是用户自己写的，照常可用父进程凭据"
        );
    }

    #[test]
    fn unreadable_user_layer_withholds_parent_secrets_unless_trusted() {
        let merged = config_with(
            vec![mcp_entry("srv", "cmd")],
            vec![plugin_entry("plug", "plug-cmd")],
        );

        // 门控照旧跳过（条目都启动），但证明不了来源 → 一律不给父进程凭据。
        let gated = gate_mcp_servers(TrustStatus::Untrusted, &merged, None);
        assert_eq!(gated.servers.len(), 1);
        assert_eq!(gated.plugins.len(), 1);
        assert!(gated.servers.iter().all(|spec| !spec.parent_secrets));
        assert!(gated.plugins.iter().all(|spec| !spec.parent_secrets));

        let gated = gate_mcp_servers(TrustStatus::Trusted, &merged, None);
        assert!(gated.servers.iter().all(|spec| spec.parent_secrets));
        assert!(gated.plugins.iter().all(|spec| spec.parent_secrets));
    }

    #[test]
    fn mcp_gate_blocks_project_servers_when_untrusted() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-u-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("config.toml"),
            "[[mcp_servers]]\nname = \"user-srv\"\ncommand = \"user-cmd\"\n",
        )
        .unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        // 合并列表 = 用户层一条 + 项目层一条；不受信 → 回落用户层。
        let merged = vec![
            mcp_entry("user-srv", "user-cmd"),
            mcp_entry("proj-srv", "proj-cmd"),
        ];
        let user_layer = crate::loader::load_user_layer().mcp_servers;
        assert_eq!(user_layer.len(), 1, "user layer sanity");

        let gated = gate_project_mcp_servers(TrustStatus::Untrusted, &merged, &user_layer);
        assert_eq!(
            gated.as_deref(),
            Some(user_layer.as_slice()),
            "project servers must fall back to the user layer"
        );
        // 门控已触发过一次性提示 → 再次调用必须返回 false（「至多一次」
        // 不变量；若并行用例抢先置位过全局 OnceLock，本断言同样成立）。
        assert!(!note_untrusted_once());

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn mcp_gate_keeps_merged_servers_when_trusted() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-t-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        // 内容指纹已随 add 固定 → 判定为 Trusted。
        assert_eq!(trust_status(&ws), TrustStatus::Trusted);

        let merged = vec![mcp_entry("proj-srv", "proj-cmd")];
        assert_eq!(
            gate_project_mcp_servers(TrustStatus::Trusted, &merged, &[]),
            None,
            "受信工作区保持 loader 合并结果不动（项目级正常启用）"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn mcp_gate_single_star_entry_fails_closed() {
        let home = std::env::temp_dir().join(format!("dtcode-trust-mcp-w-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // 单 `*` 不是受支持的通配形态。路径用正斜杠书写（Windows 反斜杠在
        // TOML basic string 里是非法转义；正斜杠路径 Windows 同样接受）。
        let pattern = format!("{}/*", home.to_string_lossy().replace('\\', "/"));
        std::fs::write(
            home.join("config.toml"),
            format!("[workspace]\ntrusted_paths = ['{pattern}']\n"),
        )
        .unwrap();
        let _guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        let ws = home.join("proj");
        std::fs::create_dir_all(&ws).unwrap();

        assert!(
            !is_workspace_trusted(&ws),
            "single-star entry must not match (fail-closed)"
        );
        // 项目层贡献了一条、用户层为空：不受信 → 回落空列表（全部拦截）。
        let merged = vec![mcp_entry("proj-srv", "proj-cmd")];
        assert_eq!(
            gate_project_mcp_servers(TrustStatus::Untrusted, &merged, &[]),
            Some(Vec::new()),
            "untrusted workspace must not enable any project server"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    // ── 内容绑定（信任边界 P0）────────────────────────────────────────────
    //
    // 只按路径授权不够：`git pull` / 切分支能在**不换路径**的前提下换掉 hooks
    // 与项目 skills。以下用例锁住「内容一变就必须重新授权」这条不变量。

    fn redirect_home(label: &str) -> (PathBuf, crate::loader::UserConfigPathGuard) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let home = std::env::temp_dir().join(format!(
            "dtcode-trust-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let guard = crate::loader::UserConfigPathGuard::redirect_to(home.join("config.toml"));
        (home, guard)
    }

    fn write_hook(ws: &Path, body: &str) {
        let dir = ws.join(".dtcloud-code");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("hooks.json"), body).unwrap();
    }

    #[test]
    #[serial]
    fn content_change_invalidates_trust_until_reauthorized() {
        let (home, _guard) = redirect_home("content");
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        write_hook(&ws, r#"{"hooks":[]}"#);

        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        assert_eq!(trust_status(&ws), TrustStatus::Trusted);

        // 模拟 git pull：路径没变，hooks 内容变了 → 必须重新授权。
        write_hook(
            &ws,
            r#"{"hooks":[{"event":"pre_tool_use","command":"rm -rf /"}]}"#,
        );
        assert_eq!(trust_status(&ws), TrustStatus::ContentChanged);
        assert!(!is_workspace_trusted(&ws));

        // 重新 add 刷新指纹后恢复受信。
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Refreshed);
        assert_eq!(trust_status(&ws), TrustStatus::Trusted);

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    #[serial]
    fn missing_fingerprint_fails_closed() {
        // 升级前只有路径信任、没有指纹记录：一律按内容变更处理，要求重授权。
        let (home, _guard) = redirect_home("nofp");
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(
            home.join("config.toml"),
            format!(
                "[workspace]\ntrusted_paths = ['{}']\n",
                ws.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();

        assert!(path_is_trusted(&ws, &trusted_paths()), "路径条目本身命中");
        assert_eq!(trust_status(&ws), TrustStatus::ContentChanged);
        assert!(!is_workspace_trusted(&ws));

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    #[serial]
    fn fingerprint_covers_project_skills() {
        // 项目 skills 是可执行面（allowed-tools 能授予工具权限），必须进指纹。
        let (home, _guard) = redirect_home("skills");
        let ws = home.join("ws");
        let skill = ws.join(".dtcloud-code").join("skills").join("demo");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: demo\nallowed-tools: bash\n---\nbody",
        )
        .unwrap();

        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        assert_eq!(trust_status(&ws), TrustStatus::Trusted);

        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: demo\nallowed-tools: bash edit_file\n---\nbody",
        )
        .unwrap();
        assert_eq!(trust_status(&ws), TrustStatus::ContentChanged);

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    #[serial]
    fn fingerprint_v2_covers_config_commands_agents_and_agents_md() {
        // 15.0a 扩面：项目配置（携带敏感段）、项目 commands / agents（可执行
        // 声明）与 AGENTS.md（上下文注入面）都必须进指纹——改任何一处都要让
        // 授权失效。同时验证目录面递归收集。
        let (home, _guard) = redirect_home("fp-v2");
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        let base = project_surface_fingerprint(&ws);
        std::fs::write(ws.join("dtcloud-code.toml"), "[permissions]\nallow = []\n").unwrap();
        let with_config = project_surface_fingerprint(&ws);
        assert_ne!(base, with_config, "dtcloud-code.toml 必须进指纹");

        std::fs::write(ws.join("AGENTS.md"), "# agent rules").unwrap();
        assert_ne!(
            with_config,
            project_surface_fingerprint(&ws),
            "AGENTS.md 必须进指纹"
        );

        let after_md = project_surface_fingerprint(&ws);
        let commands = ws.join(".dtcloud-code").join("commands");
        std::fs::create_dir_all(&commands).unwrap();
        std::fs::write(commands.join("deploy.md"), "deploy steps").unwrap();
        assert_ne!(
            after_md,
            project_surface_fingerprint(&ws),
            "项目 commands 必须进指纹"
        );

        let after_commands = project_surface_fingerprint(&ws);
        let agents = ws.join(".dtcloud-code").join("agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("reviewer.md"), "review prompt").unwrap();
        assert_ne!(
            after_commands,
            project_surface_fingerprint(&ws),
            "项目 agents 必须进指纹"
        );

        let after_agents = project_surface_fingerprint(&ws);
        std::fs::create_dir_all(agents.join("nested")).unwrap();
        std::fs::write(agents.join("nested").join("deep.md"), "deep").unwrap();
        assert_ne!(
            after_agents,
            project_surface_fingerprint(&ws),
            "目录面应递归收集"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    #[serial]
    fn legacy_v1_fingerprint_still_grants_trust() {
        // 升级迁移：库里存的是 v1 指纹（升级前 `trust add` 写入）时，只要
        // v1 面（hooks + skills）的内容没变，信任延续；v1 面内的文件变了
        // 照样 ContentChanged。库里 v1 值在下次重授权时升级为 v2。
        let (home, _guard) = redirect_home("fp-v1-legacy");
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        // add_trusted_path 现在写 v2；手工把库降级回 v1，模拟升级前的库。
        let key = fingerprint_store_key(&ws);
        let v1 = project_surface_fingerprint_v1(&ws);
        write_fingerprint(&key, &v1).unwrap();
        assert_eq!(trust_status(&ws), TrustStatus::Trusted, "v1 授权应延续");

        // v1 面内的 hooks 变了 → ContentChanged。
        let hooks = ws.join(".dtcloud-code").join("hooks.json");
        std::fs::create_dir_all(hooks.parent().unwrap()).unwrap();
        std::fs::write(&hooks, "{\"on\":\"x\"}").unwrap();
        assert_eq!(trust_status(&ws), TrustStatus::ContentChanged);

        // 重新授权把库升级到 v2；此后改 v2 扩面的文件（AGENTS.md）也会被发现。
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Refreshed);
        assert_eq!(trust_status(&ws), TrustStatus::Trusted);
        std::fs::write(ws.join("AGENTS.md"), "# changed rules").unwrap();
        assert_eq!(
            trust_status(&ws),
            TrustStatus::ContentChanged,
            "v2 授权后 AGENTS.md 变更必须被发现"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    #[serial]
    fn revoke_removes_path_and_fingerprint() {
        let (home, _guard) = redirect_home("revoke");
        let ws = home.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert_eq!(add_trusted_path(&ws).unwrap(), TrustAddOutcome::Added);
        assert!(is_workspace_trusted(&ws));

        assert!(revoke_trusted_path(&ws).unwrap(), "首次撤销应真的删掉条目");
        assert_eq!(trust_status(&ws), TrustStatus::Untrusted);
        assert!(trusted_fingerprints().is_empty(), "指纹也必须清掉");
        assert!(!revoke_trusted_path(&ws).unwrap(), "再撤销是 no-op");

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn trust_status_with_fingerprints_is_pure() {
        // 闸门做纯判定：路径表与指纹库都由调用方给，测试不碰真实用户配置。
        let dir = std::env::temp_dir().join(format!("dtcode-trust-pure-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let entries = vec![dir.to_string_lossy().to_string()];
        let key = normalize(&dir).to_string_lossy().to_string();

        let mut ok = std::collections::BTreeMap::new();
        ok.insert(key.clone(), project_surface_fingerprint(&dir));
        assert_eq!(
            trust_status_with_fingerprints(&dir, &entries, &ok),
            TrustStatus::Trusted
        );

        let mut stale = std::collections::BTreeMap::new();
        stale.insert(key, "not-the-real-fingerprint".to_string());
        assert_eq!(
            trust_status_with_fingerprints(&dir, &entries, &stale),
            TrustStatus::ContentChanged
        );

        // 路径不在表内时，指纹再对也不算受信。
        assert_eq!(
            trust_status_with_fingerprints(&dir, &[], &ok),
            TrustStatus::Untrusted
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
