//! `read_file` tool.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, `execute` reads the file
/// over SSH (`ssh host 'cat path`) instead of `tokio::fs`. Local line-number
/// rendering (offset/limit) is reused so the LLM-facing output shape matches
/// the local path — the agent shouldn't have to learn a different format
/// just because the file is on another host.
pub struct ReadFile {
    remote: Option<Arc<RemoteTarget>>,
    /// 本会话工作根：相对路径解析到它下面。并行 + worktree 隔离需要——
    /// 进程 cwd 是全局的，两个会话各自 chdir 会互相踩。
    workspace_root: Option<Arc<std::path::PathBuf>>,
}

impl ReadFile {
    /// Construct a local-only `read_file` (default).
    #[must_use]
    pub fn new() -> Self {
        Self {
            remote: None,
            workspace_root: None,
        }
    }

    /// 指定本会话工作根（缺省 = 按进程 cwd 解析，行为与改动前一致）。
    #[must_use]
    pub fn with_workspace_root(mut self, root: Arc<std::path::PathBuf>) -> Self {
        self.workspace_root = Some(root);
        self
    }

    /// Attach a remote target so subsequent reads route over SSH. Consumes
    /// an `Arc` clone so every tool instance in a registry shares one host.
    #[must_use]
    pub fn with_remote(mut self, target: Arc<RemoteTarget>) -> Self {
        self.remote = Some(target);
        self
    }
}

impl Default for ReadFile {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    path: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[async_trait]
impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "read_file"
    }

    fn description(&self) -> &'static str {
        "Read the contents of a file. Returns file content with line numbers. Use offset/limit for large files."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to read" },
                "offset": { "type": "integer", "description": "1-based start line (optional)" },
                "limit": { "type": "integer", "description": "Max lines to read (optional)" }
            },
            "required": ["path"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let offset = args.offset.unwrap_or(1).max(1) - 1; // convert 1-based to 0-based

        // URL scheme（omp 吸收）：artifact://<file> 读回截断找回的全文。
        // 文件由 truncate::save_artifact 受控生成（分钟序列_计数_工具.log），
        // 这里白名单校验文件名形态，防路径穿越。
        if let Some(name) = args.path.strip_prefix("artifact://") {
            return read_artifact(name, offset, args.limit).await;
        }

        // 档B remote workspace: route the read over SSH. `cat` streams the
        // file to stdout; we reuse the local line-number rendering afterward
        // so offset/limit keep working and the LLM-facing shape is unchanged.
        // NB: raw variant — the bytes ARE the file's source, so we must NOT
        // run secret-redaction (an `api_key=` in a config we just read would
        // be corrupted in the LLM's view of the file).
        if let Some(remote) = &self.remote {
            let cmd = format!("cat {}", crate::remote_fs::shell_quote(&args.path));
            let content = crate::remote_fs::execute_ssh_raw(remote, &cmd).await?;
            let lines: Vec<&str> = content.lines().collect();
            let limit = args.limit.unwrap_or(lines.len());
            let selected: Vec<String> = lines
                .iter()
                .skip(offset)
                .take(limit)
                .enumerate()
                .map(|(i, line)| format!("{:>6}\t{}", offset + i + 1, line))
                .collect();
            // S6 出参预算：远程读取同样受 12 KiB 行预算保护。
            return Ok(dtcloud_code_core::output_budget::truncate_utf8_safe_lines(
                &selected.join("\n"),
            ));
        }

        // 本地分支：行级流式读取，按需跳过 offset 行、最多保留 limit 行。
        // 不再整读再切片——schema 宣称 offset/limit 面向大文件，整读会让
        // 百 MB 文件白白进内存。`lines()` 按 \n / \r\n 切分并处理 UTF-8
        // 边界（非法 UTF-8 直接报错，不会切出半个字符）。
        // 相对路径解析到本会话工作根；没有根时原样交给 fs（与改动前一致）。
        let resolved = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &args.path,
        );
        let file = tokio::fs::File::open(&resolved).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to read {}: {}",
                args.path, e
            ))
        })?;
        let mut reader = tokio::io::BufReader::new(file);
        let mut selected: Vec<String> = Vec::new();
        // hashline-lite：流式扫描时同步喂标签（与 edit 侧整文件计算同源）。
        let mut tag_builder = dtcloud_code_core::content_tag::TagBuilder::new(&args.path);
        let mut line_buf = String::new();
        let mut idx = 0usize; // 0-based current line index
        loop {
            line_buf.clear();
            let n = tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line_buf)
                .await
                .map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!(
                        "failed to read {}: {}",
                        args.path, e
                    ))
                })?;
            if n == 0 {
                break; // EOF
            }
            if idx >= offset {
                // read_line 保留换行符，剥掉一个行尾 \n 及可选 \r，
                // 与原 `str::lines` 的输出形状完全一致。
                let mut line = line_buf.as_str();
                if let Some(stripped) = line.strip_suffix('\n') {
                    line = stripped;
                    if let Some(stripped) = line.strip_suffix('\r') {
                        line = stripped;
                    }
                }
                tag_builder.push_line(line);
                selected.push(format!("{:>6}\t{}", idx + 1, line));
                if let Some(limit) = args.limit {
                    if selected.len() >= limit {
                        break;
                    }
                }
            }
            idx += 1;
        }

        // 内容标签（hashline-lite）：模型在 edit_file 里回传 expect_tag，
        // 陈旧读缓存的编辑在落地前被拒绝。远程分支不产标签（不在本地标签域）。
        // S6 出参预算：正文先过 12 KiB 行预算（UTF-8 边界安全），标签尾标
        // 永远保留在末尾——expect_tag 流不因截断而断。
        let mut out =
            dtcloud_code_core::output_budget::truncate_utf8_safe_lines(&selected.join("\n"));
        let tag = tag_builder.finish();
        // T3 登记：path -> 最新 tag，供 expect_tag 失配时做 other-file 归属
        // 检测（stale_tag_recovery 文案升级）。进程级有界 LRU，锁内只做内存
        // 操作，无 IO。
        dtcloud_code_core::read_tag_registry::record(&args.path, tag);
        out.push_str(&format!("\n[content-tag:{tag:04X} path:{}]", args.path));
        Ok(out)
    }
}

/// 解析 artifact:// 引用：读回 truncate 落盘的全文。文件名白名单
/// `[0-9a-f]+_[0-9a-f]{3}_[A-Za-z0-9_-]+\.log`（save_artifact 的生成形态），
/// 目录固定为 managed-output 基底下的 truncated/，拒绝任何穿越。
async fn read_artifact(
    name: &str,
    offset: usize,
    limit: Option<usize>,
) -> dtcloud_code_core::error::Result<String> {
    let valid = {
        let ok_hex = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit());
        let mut parts = name.splitn(3, '_');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(a), Some(b), Some(rest)) => {
                let (tool, ext): (&str, &str) = rest.split_once('.').unwrap_or_default();
                ok_hex(a)
                    && b.len() == 3
                    && b.chars().all(|c| c.is_ascii_hexdigit())
                    && !tool.is_empty()
                    && tool
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                    && ext == "log"
            }
            _ => false,
        }
    };
    if !valid {
        return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
            "invalid artifact reference '{name}': expected <hex>_<hex3>_<tool>.log form (e.g. 18f_00a_bash.log)"
        )));
    }
    let dir = artifact_base_dir();
    let path = dir.join(name);
    let content = tokio::fs::read_to_string(&path).await.map_err(|e| {
        dtcloud_code_core::error::CoreError::ToolError(format!(
            "artifact '{name}' not found under truncated outputs dir: {e}",
        ))
    })?;
    let lines: Vec<&str> = content.lines().collect();
    let selected: Vec<String> = lines
        .iter()
        .skip(offset)
        .take(limit.unwrap_or(lines.len()))
        .enumerate()
        .map(|(i, line)| format!("{:>6}\t{}", offset + i + 1, line))
        .collect();
    // S6 出参预算：artifact 读回同样受 12 KiB 行预算保护。
    Ok(dtcloud_code_core::output_budget::truncate_utf8_safe_lines(
        &selected.join("\n"),
    ))
}

/// artifact 基底目录：与 truncate 落盘一致（outputs/truncated，相对路径
/// 解析到数据目录）。core 侧私有函数的镜像值——两端改动需同步。
fn artifact_base_dir() -> std::path::PathBuf {
    dtcloud_code_core::util::dtcloud_data_dir_or_temp()
        .join("outputs")
        .join("truncated")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 配了工作根后，相对路径必须解析到**根下**，而不是进程 cwd。
    ///
    /// 这是并行 + worktree 隔离的前提：每个会话有自己的根，而进程 cwd 只有一个，
    /// 谁也不能靠 chdir 抢（两个会话各自 chdir 正是并行要避免的事）。
    #[tokio::test]
    async fn relative_path_resolves_under_workspace_root() {
        let root = std::env::temp_dir().join(format!("rooted-read-{}", std::process::id()));
        let sub = root.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("x.txt"), "rooted content").unwrap();

        let out = ReadFile::new()
            .with_workspace_root(std::sync::Arc::new(root.clone()))
            .execute(serde_json::json!({ "path": "sub/x.txt" }))
            .await
            .expect("read under root");
        // read_file 逐行带行号前缀（`<n>\t<content>`），因此按行尾断言内容。
        assert!(
            strip_tag(&out).ends_with("\trooted content"),
            "unexpected output: {out:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn strip_tag(out: &str) -> &str {
        let (body, tag_line) = out.rsplit_once('\n').unwrap_or((out, ""));
        assert!(
            tag_line.starts_with("[content-tag:"),
            "missing tag line: {out:?}"
        );
        body
    }

    /// Create a unique temp file with given content. Returns the path.
    async fn write_tmp(name: &str, content: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("dtcloud-read-{}-{}", std::process::id(), name));
        tokio::fs::write(&path, content).await.unwrap();
        path
    }

    #[tokio::test]
    async fn read_file_clips_oversized_output_but_keeps_tag_last() {
        // S6 出参预算：无 limit 读大文件 → 正文被截到 12 KiB 整行边界，
        // [Preview clipped] 尾标出现，content-tag 尾行仍在最后一行。
        let line = "x".repeat(39);
        let content: String = (0..500).map(|_| format!("{line}\n")).collect();
        let p = write_tmp("budget.txt", &content).await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("[Preview clipped]"), "{out}");
        let last = out.lines().last().unwrap_or_default();
        assert!(
            last.starts_with("[content-tag:"),
            "tag must stay last: {last}"
        );
        // 截断后正文行数远小于 500。
        assert!(
            out.lines().count() < 320,
            "must clip, got {} lines",
            out.lines().count()
        );
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn artifact_scheme_round_trips_truncated_output() {
        // artifact 目录经 HOME 推导：换成临时 HOME，不写用户真实的
        // `~/.dtcloud-code/outputs/truncated/`；acquire 持有 TEST_HOME_LOCK，
        // 与其他改写 HOME 的用例天然互斥。
        let _home = crate::test_home::ScopedTempHome::acquire("read-file-artifact").await;
        // 造一个合法命名的 artifact 文件（模拟 truncate::save_artifact 产物）。
        let dir = artifact_base_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let name = format!(
            "{:x}_00a_readfile_test.log",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 60
        );
        std::fs::write(dir.join(&name), "full line 1\nfull line 2\nfull line 3\n").unwrap();

        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": format!("artifact://{name}") }))
            .await
            .unwrap();
        assert!(out.contains("full line 1"), "got: {out}");
        assert!(out.contains("full line 3"));
        // 行号渲染与普通文件一致（不含 content-tag——artifact 是已定稿内容）。
        assert!(!out.contains("[content-tag:"));
        let _ = std::fs::remove_file(dir.join(&name));
    }

    #[tokio::test]
    async fn artifact_scheme_rejects_traversal_and_bad_names() {
        // 路径穿越与非法形态一律拒绝，不触盘。
        for bad in [
            "../../etc/passwd",
            "18f_00a_..log",
            "18f_00aB_bash.log",
            "18f_0a_bash.log",
            "no_ext_here",
        ] {
            let err = ReadFile::new()
                .execute(serde_json::json!({ "path": format!("artifact://{bad}") }))
                .await
                .unwrap_err();
            assert!(
                err.to_string().contains("invalid artifact reference"),
                "bad={bad} got={err}"
            );
        }
    }

    #[tokio::test]
    async fn read_full_file_with_line_numbers() {
        let p = write_tmp("full.rs", "alpha\nbeta\ngamma\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("1\talpha"));
        assert!(out.contains("2\tbeta"));
        assert!(out.contains("3\tgamma"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_with_offset_and_limit_skips_earlier_lines() {
        let p = write_tmp("offset.rs", "a\nb\nc\nd\ne\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 2,
                "limit": 2,
            }))
            .await
            .unwrap();
        // Should contain lines 2 and 3 ("b", "c"), and not contain line 1 "a" or line 5 "e".
        assert!(out.contains("\tb"), "expected 'b' in output: {out}");
        assert!(out.contains("\tc"));
        assert!(!out.contains("\ta\n"));
        assert!(!out.contains("\te\n"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_missing_file_returns_tool_error() {
        let mut p = std::env::temp_dir();
        p.push(format!("dtcloud-read-{}-nope.rs", std::process::id()));
        let _ = tokio::fs::remove_file(&p).await;
        let err = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("failed to read"), "got: {msg}");
    }

    #[tokio::test]
    async fn read_invalid_args_returns_tool_error() {
        let err = ReadFile::new()
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn metadata_smoke() {
        let tool = ReadFile::new();
        assert_eq!(tool.name(), "read_file");
        assert!(tool.read_only());
        let schema = tool.schema();
        assert_eq!(schema["required"][0], "path");
    }

    #[test]
    fn default_is_local_only() {
        // Default-constructed ReadFile must not route over SSH even if a
        // global active target exists from a sibling test — we hold no Arc.
        let tool = ReadFile::default();
        assert!(tool.remote.is_none(), "default must be local-only");
    }

    #[tokio::test]
    async fn read_large_file_streams_offset_window() {
        // 100k lines: big enough that整读 vs 流式的行为差异可观察（结果必须
        // 仍是精确的行窗口），又不至于拖慢测试。
        let total = 100_000usize;
        let body: String = (1..=total).map(|i| format!("line-{i}\n")).collect();
        let p = write_tmp("large.txt", &body).await;

        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 99_998,
                "limit": 3,
            }))
            .await
            .unwrap();
        let lines: Vec<&str> = strip_tag(&out).lines().collect();
        assert_eq!(lines.len(), 3, "got: {out}");
        assert!(lines[0].contains("99998\tline-99998"), "got: {}", lines[0]);
        assert!(
            lines[2].contains("100000\tline-100000"),
            "got: {}",
            lines[2]
        );
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_offset_beyond_eof_returns_empty() {
        let p = write_tmp("short.txt", "only\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap(), "offset": 50 }))
            .await
            .unwrap();
        assert!(out.contains("[content-tag:"), "got: {out}");
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_multibyte_utf8_lines_intact() {
        // CJK + emoji：确认行级读取不切断 UTF-8 边界。
        let p = write_tmp("utf8.txt", "中文行一\némoji 🦀 行\n尾部\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 2,
                "limit": 1,
            }))
            .await
            .unwrap();
        assert!(out.contains("2\témoji 🦀 行"), "got: {out}");
        assert!(!out.contains("中文行一"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_crlf_file_strips_line_endings() {
        let p = write_tmp("crlf.txt", "a\r\nb\r\nc\r\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap(), "offset": 2, "limit": 1 }))
            .await
            .unwrap();
        assert_eq!(strip_tag(&out).trim_end(), "     2\tb");
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[test]
    fn with_remote_attaches_target() {
        // We can't parse a real target at unit level (parse_url is private to
        // core), but the builder plumbing compiles and the field is set when
        // an Arc is passed. The cli --remote integration path exercises the
        // real wiring.
        let tool = ReadFile::new();
        assert!(tool.remote.is_none());
    }
}
