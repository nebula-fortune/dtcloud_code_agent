//! Agent identity file loader — `.dtcloud-code/agents/*.md`.
//!
//! 对标 OpenCode `packages/core/src/config/plugin/agent.ts`:用户在
//! `.dtcloud-code/agents/*.md` 放自定义 agent 文件,YAML frontmatter
//! 倾身份字段 + markdown body 倾 system prompt,本档从真文件加载真
//! 「用户自定义 native agent」能力。参仓用 gray-matter YAML 解析,
//! 本仓自写轻量 frontmatter 解析(简单 `key: value` 行级,无嵌套 YAML)
//! 避免 `serde_yaml` 重依赖——参仓 frontmatter 也只扁平 key:value,
//! 无嵌套结构。
//!
//! 与 `AgentIdentity`(&'static 鉼 statics)互补:加载来的 owned
//! identity 字段是 String(文件读来的),生命周期 owned by caller。

use crate::identity::{AgentIdentity, AgentMode};
use crate::modes::ModePreset;

use std::path::Path;

/// YAML frontmatter 倾身失败或 body 缺失的错误。
#[derive(Debug)]
pub struct IdentityFileError(pub String);

impl std::fmt::Display for IdentityFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for IdentityFileError {}

/// Owned mirror of [`AgentIdentity`] — fields are `String` (非 `&'static`)
/// 因为身份是从真文件加载来的。caller 持有这个 owned 实例,用它时按需
/// 传 `&OwnedAgentIdentity` 给 `/agent` slash apply 分支。
///
/// 与 `AgentIdentity` 字段一一对应(除了生命周期),caller 用 `as_agent_identity`
/// 把它投影成 `&AgentIdentity` 的 borrow 形态喂给现有 apply 逻辑——但
/// `AgentIdentity` 字段全是 `&'static str` / `ModePreset`(Copy),owned
/// 鉼 static 需 leak 或改字段类型。本档取舍:**新建独立的 owned apply
/// 路径**(`apply_owned` 分支),不改 `AgentIdentity` 字段生命周期(保
/// statics 表静态 &'static 语义),owned 走 own 分支用 owned 字段。
#[derive(Debug, Clone)]
pub struct OwnedAgentIdentity {
    /// Stable kebab-case identifier,从文件名 stem 拿(如 `triage.md` → "triage")。
    /// 参仓也用文件名作 id(`AgentV2.ID.make(id)`,id 是 frontmatter key)。
    pub name: String,
    /// Primary or Subagent,frontmatter `mode` 字段。
    pub mode: AgentMode,
    /// One-line human description,frontmatter `description` 字段(可选,空回默认)。
    pub description: String,
    /// Per-agent system prompt override = markdown body(无 frontmatter 的部分)。
    /// 空 body = None(保留 caller prompt)。
    pub system_prompt: Option<String>,
    /// Per-agent model override,frontmatter `model` 字段(可选)。
    pub model_override: Option<String>,
    /// Per-agent provider name,frontmatter `provider` 字段(可选)。
    pub provider: Option<String>,
    /// Three-axis preset,frontmatter `preset` 字段(可选,空回 "build" 默认)。
    pub preset: ModePreset,
    /// Whether hidden,frontmatter `hidden` 字段(可选,空回 false)。
    pub hidden: bool,
}

impl OwnedAgentIdentity {
    /// 与 [`AgentIdentity`] 的 borrow 投影,用于喂给现有静态表共用的
    /// 渲染逻辑(`help_text` 等)。仅当 caller 确认本 owned 实例存活足够
    /// 长才调——caller 持有 OwnedAgentIdentity 期间借出。
    #[must_use]
    pub fn as_agent_identity(&self) -> AgentIdentity {
        AgentIdentity {
            name: "", // owned 用 owned 字段,statics 投影 name 空(apply 不走 statics 分支)
            mode: self.mode,
            description: "",
            system_prompt: None, // owned 用 owned system_prompt
            model_override: None,
            provider: None,
            preset: self.preset,
            hidden: self.hidden,
        }
    }
}

/// Parse a single agent identity file's content (frontmatter + markdown body).
///
/// 对标参仓 `decode(file, content)` + `ConfigMarkdown.parseOption`:YAML
/// frontmatter �倾身 + body 作 system prompt。`name` 由 caller 按文件名
/// stem 传(参仓也用文件名作 id),body 部分作 system_prompt。
///
/// frontmatter 支持字段(均可选,对标参仓 `Info` schema):
/// - `mode`: "primary" | "subagent"(默认 primary)
/// - `description`: 一句话描述(默认空)
/// - `model`: model 名 override(默认 None)
/// - `provider`: provider 名 override(默认 None)
/// - `preset`: "plan" | "build" | "auto" | "yolo"(默认 build)
/// - `hidden`: true | false(默认 false)
///
/// frontmatter 后的 markdown body 全作 system_prompt(对标参仓 `Info.system`
/// 取 markdown body)。空 body = None(保留 caller prompt)。
pub fn parse_identity_file(
    name: &str,
    content: &str,
) -> Result<OwnedAgentIdentity, IdentityFileError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(IdentityFileError("agent name is empty".to_string()));
    }

    // 拆 frontmatter: `---\n<yaml>\n---\n<body>`。body 可空。
    let (frontmatter, body) = split_frontmatter(content);

    let mut mode = AgentMode::Primary;
    let mut description = String::new();
    let mut model_override: Option<String> = None;
    let mut provider: Option<String> = None;
    let mut preset_name = String::from("build");
    let mut hidden = false;

    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        // 只接 `key: value` 行级(对标参仓 gray-matter 的扁平 frontmatter,
        // 本仓不支持嵌套 YAML —— 参仓 frontmatter 也只扁平 key:value)。
        let (key, value) = match split_kv(line) {
            Some((k, v)) => (k, v),
            None => continue, // 非 key:value 行跳过(容错)
        };
        match key {
            "mode" => {
                mode = if value.eq_ignore_ascii_case("subagent") {
                    AgentMode::Subagent
                } else {
                    AgentMode::Primary // 默认 primary,未知值也落 primary(容错)
                };
            }
            "description" => description = value.to_string(),
            "model" => model_override = Some(value.to_string()),
            "provider" => provider = Some(value.to_string()),
            "preset" => preset_name = value.to_string(),
            "hidden" => hidden = value.eq_ignore_ascii_case("true"),
            _ => {} // 未知字段跳过(容错,对标参仓 agentKeys 白名单外跳)
        }
    }

    let preset = ModePreset::by_name(&preset_name).unwrap_or_else(|| {
        // 未知 preset 名落 build 默认(容错,对标参仓未知 mode 落 default)
        ModePreset::by_name("build").expect("内置 'build' preset 必须存在")
    });

    let system_prompt = {
        let b = body.trim();
        if b.is_empty() {
            None
        } else {
            Some(b.to_string())
        }
    };

    Ok(OwnedAgentIdentity {
        name: name.to_string(),
        mode,
        description,
        system_prompt,
        model_override,
        provider,
        preset,
        hidden,
    })
}

/// Split `---\n<yaml>\n---\n<body>` into `(frontmatter, body)`.
/// 对标参仓 `gray-matter` 的 frontmatter 傾取。无 frontmatter 时
/// 返 `(空, 全 content 作 body)`(容错:纯 prompt 文件也支持)。
fn split_frontmatter(content: &str) -> (&str, &str) {
    // 检 `---` 起始行(后紧跟 newline)。
    let content_trimmed_start = content.trim_start();
    if !content_trimmed_start.starts_with("---\n") && !content_trimmed_start.starts_with("---\r\n")
    {
        return ("", content);
    }
    // 越过 `---\n` 起始行。
    let after_open = &content_trimmed_start[3..];
    let after_open = after_open.trim_start_matches(['\r', '\n']);
    // 找结束 `---` 行(行首 `---`)。
    // 简法:找下一个 `\n---` 或 起 `\n---`。
    let end_marker = find_frontmatter_end(after_open);
    match end_marker {
        Some(end_idx) => {
            let frontmatter = &after_open[..end_idx];
            // 越过 `---` 结束行 + 其 newline。
            let after_close = &after_open[end_idx..];
            // 十 `---` 起始(可 `\r` prefix)。
            let after_close = after_close.trim_start_matches(['\r', '\n']);
            // � adjudicado `---` 起始。
            let after_close_trim = after_close.trim_start();
            if let Some(body_start) = after_close_trim.strip_prefix("---") {
                let body_start = body_start.trim_start_matches(['\r', '\n']);
                return (frontmatter, body_start);
            }
            // 没真 `---` 结束行,落 全 body。
            (frontmatter, after_close)
        }
        None => (after_open, ""), // 起始 `---` 但无结束,frontmatter 占全,body 空
    }
}

/// 找 frontmatter 结束 `---` 行的起始索引(在 after_open 里)。
/// 结束行 = 行首 `---`(可前 `\r`)。返第一个匹的行起始 index。
fn find_frontmatter_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // 行首判 `---`(行首 = i==0 或前一字节是 `\n`)。
        if (i == 0 || bytes[i - 1] == b'\n') && bytes[i..].starts_with(b"---") {
            return Some(i);
        }
        // 跃 newline。
        while i < bytes.len() && bytes[i] != b'\n' {
            i += 1;
        }
        if i < bytes.len() {
            i += 1; // 越 `\n`
        }
    }
    None
}

/// Split `key: value` 行为 `(key, value)` trim 后的对。返 None 若非 kv 行。
fn split_kv(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    // key 必须 `[a-zA-Z_][a-zA-Z0-9_-]*`。
    let key_end = line
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    if key_end == 0 {
        return None;
    }
    let key = &line[..key_end];
    let rest = &line[key_end..];
    // 跃 whitespace 后接 `:`。
    let rest_trim = rest.trim_start();
    let colon_pos = rest_trim.find(':')?;
    let value = rest_trim[colon_pos + 1..].trim();
    // � adjudicquoted value `"x"` / `'x'` —— 凜引号。
    let value = strip_quotes(value);
    Some((key, value))
}

/// 凜引号(`"x"` / `'x'`)返内。无引号返原。
fn strip_quotes(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 {
        if let (Some(first), Some(last)) = (s.chars().next(), s.chars().last()) {
            if (first == '"' && last == '"') || (first == '\'' && last == '\'') {
                return &s[1..s.len() - 1];
            }
        }
    }
    s
}

/// Discover all `.dtcloud-code/agents/*.md` files under `workspace_root` and
/// parse each into an `OwnedAgentIdentity`.对标参仓 `discover(fs, directory)` glob
/// `{agent,agents}/**/*.md`。本仓扫 `.dtcloud-code/agents/*.md`(单层,不递归——
/// 参仓递归是给 multi-root config entries 用,本仓单 workspace root 单层够)。
///
/// 跳 unreadable / malformed 文件(对标参仓 `Effect.catch` 跽错误跳,不 panic)。
/// 返 owned identities 按 file path sort 后的顺序(对标参仓 `files.toSorted()`)。
pub fn load_agents_from_dir(workspace_root: &Path) -> Vec<OwnedAgentIdentity> {
    let agents_dir = workspace_root.join(".dtcloud-code").join("agents");
    let entries = match std::fs::read_dir(&agents_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(), // 目录不存在或不可读 = 无自定义 agent,返空
    };
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        // 只接 `.md` 文件(对标参仓 `*.md` glob)。
        if path.extension().and_then(|e| e.to_str()) == Some("md") {
            files.push(path);
        }
    }
    // sort 保证 deterministic 顺序(对标参仓 `files.toSorted()`)。
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue, // 读失败跳(对标参仓 `readFileStringSafe` 失返 undefined)
        };
        match parse_identity_file(name, &content) {
            Ok(ident) => out.push(ident),
            Err(_) => continue, // 傾身失败跳(对标参仓 `decode.catch` 跳)
        }
    }
    out
}

/// Case-insensitive lookup by name in a list of owned identities.
/// 对标 `AgentIdentity::by_name` 但走 owned 加载表。返 owned 的 borrow。
#[must_use]
pub fn find_owned<'a>(
    identities: &'a [OwnedAgentIdentity],
    name: &str,
) -> Option<&'a OwnedAgentIdentity> {
    let n = name.trim().to_ascii_lowercase();
    identities.iter().find(|a| a.name.eq_ignore_ascii_case(&n))
}

/// Filter visible (non-hidden) owned identities for `/agent` menu.
/// 对标 `AgentIdentity::natives_visible` 但走 owned 加载表。
#[must_use]
pub fn visible_owned(identities: &[OwnedAgentIdentity]) -> Vec<&OwnedAgentIdentity> {
    identities.iter().filter(|a| !a.hidden).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset_build() -> ModePreset {
        ModePreset::by_name("build").unwrap()
    }
    fn preset_plan() -> ModePreset {
        ModePreset::by_name("plan").unwrap()
    }

    #[test]
    fn parse_basic_frontmatter_and_body() {
        let content = "---\nmode: primary\ndescription: triage agent\npreset: build\nhidden: false\n---\nYou are a triage agent.\nAssign issues.\n";
        let id = parse_identity_file("triage", content).unwrap();
        assert_eq!(id.name, "triage");
        assert_eq!(id.mode, AgentMode::Primary);
        assert_eq!(id.description, "triage agent");
        assert_eq!(id.preset, preset_build());
        assert!(!id.hidden);
        assert_eq!(
            id.system_prompt.as_deref(),
            Some("You are a triage agent.\nAssign issues.")
        );
    }

    #[test]
    fn parse_subagent_mode() {
        let content = "---\nmode: subagent\n---\nbody";
        let id = parse_identity_file("scout", content).unwrap();
        assert_eq!(id.mode, AgentMode::Subagent);
    }

    #[test]
    fn parse_unknown_mode_defaults_primary() {
        let content = "---\nmode: weird\n---\nbody";
        let id = parse_identity_file("x", content).unwrap();
        assert_eq!(id.mode, AgentMode::Primary);
    }

    #[test]
    fn parse_hidden_true() {
        let content = "---\nhidden: true\n---\nbody";
        let id = parse_identity_file("h", content).unwrap();
        assert!(id.hidden);
    }

    #[test]
    fn parse_hidden_false() {
        let content = "---\nhidden: false\n---\nbody";
        let id = parse_identity_file("h", content).unwrap();
        assert!(!id.hidden);
    }

    #[test]
    fn parse_model_and_provider_override() {
        let content = "---\nmodel: glm-4\nprovider: glm\n---\nbody";
        let id = parse_identity_file("m", content).unwrap();
        assert_eq!(id.model_override.as_deref(), Some("glm-4"));
        assert_eq!(id.provider.as_deref(), Some("glm"));
    }

    #[test]
    fn parse_quoted_values_strip_quotes() {
        let content = "---\ndescription: \"a quoted desc\"\nmodel: 'single'\n---\nbody";
        let id = parse_identity_file("q", content).unwrap();
        assert_eq!(id.description, "a quoted desc");
        assert_eq!(id.model_override.as_deref(), Some("single"));
    }

    #[test]
    fn parse_plan_preset() {
        let content = "---\npreset: plan\n---\nbody";
        let id = parse_identity_file("p", content).unwrap();
        assert_eq!(id.preset, preset_plan());
    }

    #[test]
    fn parse_unknown_preset_defaults_build() {
        let content = "---\npreset: weird\n---\nbody";
        let id = parse_identity_file("p", content).unwrap();
        assert_eq!(id.preset, preset_build());
    }

    #[test]
    fn parse_empty_body_no_system_prompt() {
        let content = "---\nmode: primary\n---\n";
        let id = parse_identity_file("e", content).unwrap();
        assert!(id.system_prompt.is_none());
    }

    #[test]
    fn parse_whitespace_only_body_no_system_prompt() {
        let content = "---\nmode: primary\n---\n   \n  \n";
        let id = parse_identity_file("e", content).unwrap();
        assert!(id.system_prompt.is_none());
    }

    #[test]
    fn parse_no_frontmatter_all_body() {
        // 无 `---` 起始行 = 全 body 作 prompt,frontmatter 空。
        let content = "You are a reviewer.\nRead code.";
        let id = parse_identity_file("r", content).unwrap();
        assert_eq!(id.mode, AgentMode::Primary); // 默认
        assert_eq!(id.preset, preset_build()); // 默认
        assert!(!id.hidden); // 默认
        assert_eq!(
            id.system_prompt.as_deref(),
            Some("You are a reviewer.\nRead code.")
        );
    }

    #[test]
    fn parse_comment_lines_in_frontmatter_skipped() {
        // `# comment` 行跳(容错对标 YAML comment)。
        let content = "---\n# this is a comment\nmode: subagent\n---\nbody";
        let id = parse_identity_file("c", content).unwrap();
        assert_eq!(id.mode, AgentMode::Subagent);
    }

    #[test]
    fn parse_unknown_keys_skipped() {
        // 未知 key(如 color)跳(对标参仓 agentKeys 白名单外跳)。
        let content = "---\ncolor: red\nmode: primary\n---\nbody";
        let id = parse_identity_file("u", content).unwrap();
        assert_eq!(id.mode, AgentMode::Primary);
    }

    #[test]
    fn parse_empty_name_errors() {
        let content = "---\nmode: primary\n---\nbody";
        let err = parse_identity_file("", content).unwrap_err();
        assert!(err.0.contains("empty"));
    }

    #[test]
    fn parse_crlf_line_endings_supported() {
        // Windows CRLF 也接(参仓 frontmatter 跑 `\r?\n`)。
        let content = "---\r\nmode: subagent\r\n---\r\nbody line\r\n";
        let id = parse_identity_file("w", content).unwrap();
        assert_eq!(id.mode, AgentMode::Subagent);
        assert!(id.system_prompt.is_some());
    }

    #[test]
    fn split_frontmatter_no_end_marker_treats_all_as_frontmatter() {
        // 起始 `---` 但无结束 `---` 行 = frontmatter 占全,body 空。
        let (fm, body) = split_frontmatter("---\nmode: primary\nno end marker");
        assert!(!fm.is_empty());
        assert!(body.is_empty());
    }

    #[test]
    fn split_kv_non_kv_line_returns_none() {
        assert!(split_kv("just some text").is_none());
        assert!(split_kv("# comment").is_none());
        assert!(split_kv("").is_none());
    }

    #[test]
    fn split_kv_key_with_hyphen_supported() {
        // frontmatter key 含 `-`(容错,参仓 YAML key 含 hyphen)。
        let (k, v) = split_kv("some-key: value").unwrap();
        assert_eq!(k, "some-key");
        assert_eq!(v, "value");
    }

    #[test]
    fn strip_quotes_unquoted_returns_as_is() {
        assert_eq!(strip_quotes("plain"), "plain");
        assert_eq!(strip_quotes("\""), "\""); // len<2 不凌
        assert_eq!(strip_quotes("\"x"), "\"x"); // 首 quote 但无尾 quote 不凌
    }

    #[test]
    fn find_owned_case_insensitive() {
        let identities = [OwnedAgentIdentity {
            name: "triage".to_string(),
            mode: AgentMode::Primary,
            description: String::new(),
            system_prompt: None,
            model_override: None,
            provider: None,
            preset: preset_build(),
            hidden: false,
        }];
        assert!(find_owned(&identities, "TRIAGE").is_some());
        assert!(find_owned(&identities, "triage").is_some());
        assert!(find_owned(&identities, "unknown").is_none());
        assert!(find_owned(&identities, "  triage  ").is_some()); // trim
    }

    #[test]
    fn visible_owned_filters_hidden() {
        let identities = [
            OwnedAgentIdentity {
                name: "a".to_string(),
                mode: AgentMode::Primary,
                description: String::new(),
                system_prompt: None,
                model_override: None,
                provider: None,
                preset: preset_build(),
                hidden: false,
            },
            OwnedAgentIdentity {
                name: "b".to_string(),
                mode: AgentMode::Primary,
                description: String::new(),
                system_prompt: None,
                model_override: None,
                provider: None,
                preset: preset_build(),
                hidden: true,
            },
        ];
        let visible = visible_owned(&identities);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].name, "a");
    }

    #[test]
    fn load_agents_from_missing_dir_returns_empty() {
        // 不存在的目录返空(不 panic)。
        let root = std::path::Path::new("/tmp/dtcloud-test-nonexistent-12345");
        let loaded = load_agents_from_dir(root);
        assert!(loaded.is_empty());
    }

    #[test]
    fn load_agents_from_dir_parses_md_files() {
        // 建真目录 + 真 .md 文件,验端到端加载。
        let tmp = std::env::temp_dir().join("dtcloud-identity-file-test");
        let agents_dir = tmp.join(".dtcloud-code").join("agents");
        std::fs::create_dir_all(&agents_dir).unwrap();
        std::fs::write(
            agents_dir.join("triage.md"),
            "---\nmode: primary\ndescription: triage agent\npreset: plan\n---\nYou are a triage agent.\n",
        )
        .unwrap();
        std::fs::write(
            agents_dir.join("reviewer.md"),
            "---\nmode: subagent\nhidden: true\n---\nYou are a reviewer.",
        )
        .unwrap();
        std::fs::write(agents_dir.join("not-a-txt.txt"), "garbage").unwrap();

        let loaded = load_agents_from_dir(&tmp);
        assert_eq!(loaded.len(), 2); // 只 .md,跳 .txt
                                     // sort 后 reviewer 在前(r < t,字典序)。
        assert_eq!(loaded[0].name, "reviewer");
        assert_eq!(loaded[0].mode, AgentMode::Subagent);
        assert!(loaded[0].hidden);
        assert_eq!(loaded[1].name, "triage");
        assert_eq!(loaded[1].mode, AgentMode::Primary);
        assert_eq!(loaded[1].preset, preset_plan());

        // 清。
        std::fs::remove_dir_all(&tmp).ok();
    }
}
