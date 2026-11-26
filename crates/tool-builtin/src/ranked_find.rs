//! ranked_find：关键词 → 文件的词法排序发现（RFC batch10 S5）。
//!
//! **算法移植自 omp `ranked_find.rs`**（上游 Oh My Pi v19.0.0 `jfind/lexical.ts`
//! 的移植，笔记 `_tmp-omp-notes/cli-mcp-ecosystem.md` §5.1）。要点：
//!
//! - 查询处理：按非字母数字下划线切词 → 小写去重 → ≤12 词；
//! - 扫描：所有词 regex-escape 拼交替 pattern，case-insensitive 一次过；
//!   **5 秒硬预算**；每文件命中行上限 64、每文件证据行 ≤3（按 coverage ↓ /
//!   行号 ↑ 挑）；
//! - 打分：IDF = `ln((files_searched+1)/(df+1))` clamp [0.5, 6]；每词贡献 =
//!   weight × (路径命中 2.0 加成 + ln(1+行命中数))；
//! - 排序：**matched_terms 数 ↓ → score ↓ → 路径字典序 ↑**（多词覆盖优先于
//!   词频——上游测试：`payment×4` 的 a.txt 输给两词各一次的 b.txt）。
//!
//! 适配点：omp 走其 `omp_xfs::grep`（专用 2-worker runtime + timeout）；
//! 我们复用 S2 的 `walk::collect_files` + grep-regex 字节级匹配，
//! 5 秒预算用 `Instant` 在扫描循环内检查（含 walk 计时），语义等价。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use grep_matcher::Matcher;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// 硬预算：超时即截断并标注（omp 同款 5 秒）。
const SCAN_BUDGET: Duration = Duration::from_secs(5);
/// 切词上限（omp 同款）。
const MAX_WORDS: usize = 12;
/// 扫描文件数上限（与 grep_tool 的 MAX_FILES 对齐）。
const MAX_FILES: usize = 10_000;
/// 单文件读入上限（与 grep_tool 对齐；超限计 skipped_oversized）。
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// 每文件参与计数的命中行上限（omp per-file 64）。
const PER_FILE_LINE_CAP: usize = 64;
/// 每文件证据行数（omp 同款 ≤3）。
const EVIDENCE_PER_FILE: usize = 3;
/// 证据行显示宽度截断（omp max_columns 240）。
const EVIDENCE_COLUMNS: usize = 240;
/// 二进制检测窗口（与 grep_tool 同语义）。
const BINARY_PROBE_BYTES: usize = 64 * 1024;
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

#[derive(Deserialize)]
struct Args {
    /// 关键词串（自然写法，工具自行切词）。
    query: String,
    /// 搜索根目录（默认 "."）。
    #[serde(default)]
    root: Option<String>,
    /// 返回文件数上限（默认 50，最大 200）。
    #[serde(default)]
    limit: Option<usize>,
}

/// 查询切词：非字母数字（含下划线）为界 → 小写 → 去重 → ≤12 词。
/// snake_case 标识符因此拆成多词（"db_pool" → db/pool），提高代码检索召回。
fn tokenize(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for seg in query.split(|c: char| !c.is_alphanumeric()) {
        let w = seg.to_lowercase();
        if !w.is_empty() && !out.contains(&w) {
            out.push(w);
            if out.len() == MAX_WORDS {
                break;
            }
        }
    }
    out
}

/// 单文件候选结果（打分在 df 齐了之后统一算）。
struct Candidate {
    path: String,
    /// 词 → 文件内命中行数（内容命中）。
    per_word_lines: Vec<(String, usize)>,
    /// 证据行：(行号, coverage, 文本)。
    evidence: Vec<(usize, usize, String)>,
    /// 路径命中的词（不含内容命中）。
    path_only_words: Vec<String>,
}

struct ScanOut {
    words: Vec<String>,
    files_searched: usize,
    scan_truncated: bool,
    skipped_oversized: usize,
    results_truncated: bool,
    results: Vec<serde_json::Value>,
}

/// 行切分，与 grep_tool 同语义（\n 分行、剥 \r、末行无换行也算）。
fn line_ranges(bytes: &[u8]) -> Vec<(usize, usize)> {
    let total = bytes.len();
    let mut ranges = Vec::new();
    let mut pos = 0usize;
    while pos < total {
        let nl = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| pos + p);
        let mut end = nl.unwrap_or(total);
        if end > pos && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        ranges.push((pos, end));
        match nl {
            Some(n) => {
                pos = n + 1;
                if pos == total {
                    break;
                }
            }
            None => break,
        }
    }
    ranges
}

/// 词表按长度降序拼交替 pattern（长词优先，保证 span 归属最长词；
/// 本实现用逐词小写包含做归属，此 pattern 仅作行级快速过滤）。
fn alternation(words: &[String]) -> String {
    let mut sorted: Vec<&String> = words.iter().collect();
    sorted.sort_by_key(|w| std::cmp::Reverse(w.len()));
    sorted
        .iter()
        .map(|w| regex::escape(w))
        .collect::<Vec<_>>()
        .join("|")
}

fn scan(root: &Path, words: &[String], limit: usize) -> ScanOut {
    let started = Instant::now();
    let mut out = ScanOut {
        words: words.to_vec(),
        files_searched: 0,
        scan_truncated: false,
        skipped_oversized: 0,
        results_truncated: false,
        results: Vec::new(),
    };

    let walk = crate::walk::collect_files(
        root,
        None,
        Some(MAX_FILES),
        &["target", "node_modules", "__pycache__"],
        &CancellationToken::new(),
    );
    if walk.truncated.is_some() {
        out.scan_truncated = true;
    }

    let Ok(matcher) = grep_regex::RegexMatcherBuilder::new()
        .case_insensitive(true)
        .build(&alternation(words))
    else {
        // 字面量交替 pattern 实际不会编译失败；防御性降级为空结果。
        return out;
    };

    let mut candidates: Vec<Candidate> = Vec::new();
    let mut df: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();

    for path in &walk.files {
        if started.elapsed() >= SCAN_BUDGET {
            out.scan_truncated = true;
            break;
        }
        let Ok(md) = std::fs::metadata(path) else {
            continue;
        };
        if md.len() > MAX_FILE_BYTES {
            out.skipped_oversized += 1;
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.iter().take(BINARY_PROBE_BYTES).any(|&b| b == 0) {
            continue;
        }
        out.files_searched += 1;

        let path_lower = path.to_string_lossy().to_lowercase();
        let mut per_word_lines: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        let mut hit_lines: Vec<(usize, usize, String)> = Vec::new();
        for (idx, (start, end)) in line_ranges(&bytes).iter().enumerate() {
            if !matcher.is_match(&bytes[*start..*end]).unwrap_or(false) {
                continue;
            }
            let lower = String::from_utf8_lossy(&bytes[*start..*end]).to_lowercase();
            let hit: Vec<&String> = words
                .iter()
                .filter(|w| lower.contains(w.as_str()))
                .collect();
            if hit.is_empty() {
                continue;
            }
            if hit_lines.len() < PER_FILE_LINE_CAP {
                let mut text = String::from_utf8_lossy(&bytes[*start..*end]).to_string();
                // 字符级截断（omp floor_char_boundary + … 的简化：lossy 后
                // 直接按字符边界取前 EVIDENCE_COLUMNS 列）。
                if text.chars().count() > EVIDENCE_COLUMNS {
                    text = text.chars().take(EVIDENCE_COLUMNS).collect();
                }
                hit_lines.push((idx + 1, hit.len(), text));
            }
            for w in hit {
                *per_word_lines.entry(w.as_str()).or_insert(0) += 1;
            }
        }
        if per_word_lines.is_empty() {
            // 纯路径命中的文件仍参评（omp 语义）：路径含词也算候选。
            let path_only_words: Vec<String> = words
                .iter()
                .filter(|w| path_lower.contains(w.as_str()))
                .cloned()
                .collect();
            if path_only_words.is_empty() {
                continue;
            }
            hit_lines.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            hit_lines.truncate(EVIDENCE_PER_FILE);
            hit_lines.sort_by_key(|(line, _, _)| *line);
            candidates.push(Candidate {
                path: path.to_string_lossy().to_string(),
                per_word_lines: Vec::new(),
                evidence: hit_lines,
                path_only_words,
            });
            continue;
        }

        // df：内容命中文件数（路径命中不计 df，omp 语义）。
        for w in per_word_lines.keys() {
            *df.entry(w).or_insert(0) += 1;
        }
        // 路径加成：路径含词但内容未命中的词，单独记（参与 matched_terms
        // 与打分的 2.0 加成，无 ln 项）。
        let path_only_words: Vec<String> = words
            .iter()
            .filter(|w| !per_word_lines.contains_key(w.as_str()) && path_lower.contains(w.as_str()))
            .cloned()
            .collect();

        // 证据行：按 coverage ↓ / 行号 ↑ 挑 ≤3，展示按行号升序。
        hit_lines.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        hit_lines.truncate(EVIDENCE_PER_FILE);
        hit_lines.sort_by_key(|(line, _, _)| *line);

        candidates.push(Candidate {
            path: path.to_string_lossy().to_string(),
            per_word_lines: per_word_lines
                .into_iter()
                .map(|(w, n)| (w.to_string(), n))
                .collect(),
            evidence: hit_lines,
            path_only_words,
        });
    }

    // IDF：clamp [0.5, 6]（omp 公式）。
    let files = out.files_searched;
    let idf = |w: &str| -> f64 {
        let d = df.get(w).copied().unwrap_or(0);
        let raw = ((files as f64 + 1.0) / (d as f64 + 1.0)).ln();
        raw.clamp(0.5, 6.0)
    };

    // 打分 + 排序：matched_terms ↓ → score ↓ → 路径字典序 ↑。
    let mut scored: Vec<(usize, f64, &Candidate)> = candidates
        .iter()
        .map(|c| {
            let path_lower = c.path.to_lowercase();
            let content_terms = c.per_word_lines.len();
            let matched_terms = content_terms + c.path_only_words.len();
            let mut score = 0.0f64;
            for (w, lines) in &c.per_word_lines {
                let bonus = if path_lower.contains(w) { 2.0 } else { 0.0 };
                score += idf(w) * (bonus + (1.0 + *lines as f64).ln());
            }
            for w in &c.path_only_words {
                score += idf(w) * 2.0;
            }
            (matched_terms, score, c)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.total_cmp(&a.1))
            .then(a.2.path.cmp(&b.2.path))
    });

    out.results_truncated = scored.len() > limit;
    for (matched_terms, score, c) in scored.into_iter().take(limit) {
        let evidence: Vec<serde_json::Value> = c
            .evidence
            .iter()
            .map(|(line, coverage, text)| {
                serde_json::json!({ "line": line, "coverage": coverage, "text": text })
            })
            .collect();
        out.results.push(serde_json::json!({
            "path": c.path,
            "score": (score * 1000.0).round() / 1000.0,
            "matched_terms": matched_terms,
            "per_word_lines": c.per_word_lines
                .iter()
                .map(|(w, n)| serde_json::json!({ "word": w, "lines": n }))
                .collect::<Vec<_>>(),
            "evidence": evidence,
        }));
    }
    out
}

/// 关键词 → 文件的词法排序发现（只读）。
pub struct RankedFind;

impl RankedFind {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for RankedFind {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for RankedFind {
    fn name(&self) -> &'static str {
        "ranked_find"
    }

    fn description(&self) -> &'static str {
        "Find files by keywords, ranked lexically: multi-term coverage beats raw frequency, rare terms (IDF) outweigh common ones, path-name hits get a 2.0 bonus, 5s scan budget with truncation flags. Use to locate the few files an agent needs from a large tree."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Keywords, e.g. \"db_pool migration\"; split on non-word chars, lowercase, dedup, max 12 terms" },
                "root": { "type": "string", "description": "Directory to scan (default: current dir)" },
                "limit": { "type": "integer", "description": "Max files returned (default 50, max 200)" }
            },
            "required": ["query"]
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
        let words = tokenize(&args.query);
        if words.is_empty() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(
                "query produced no usable keywords".to_string(),
            ));
        }
        let limit = args.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let root: PathBuf = PathBuf::from(args.root.unwrap_or_else(|| ".".to_string()));

        // 同步扫描（ignore walk + 字节级匹配）按 workspace 异步纪律入
        // spawn_blocking；5s 预算在阻塞侧由 Instant 检查。
        let words_cloned = words.clone();
        let out = tokio::task::spawn_blocking(move || scan(&root, &words_cloned, limit))
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("scan task failed: {e}"))
            })?;

        let body = serde_json::json!({
            "query_terms": out.words,
            "files_searched": out.files_searched,
            "scan_truncated": out.scan_truncated,
            "skipped_oversized": out.skipped_oversized,
            "results_truncated": out.results_truncated,
            "results": out.results,
        });
        Ok(serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(label: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-rf-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn paths(out: &str) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_str(out).unwrap();
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["path"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn multi_term_coverage_beats_repetition() {
        // omp 上游经典用例：payment×4 的 a.txt 输给两词各一次的 b.txt。
        let dir = tmp_dir("coverage");
        std::fs::write(dir.join("a.txt"), "payment payment payment payment\n").unwrap();
        std::fs::write(dir.join("b.txt"), "payment\nrefund\n").unwrap();
        let out = RankedFind::new()
            .execute(
                serde_json::json!({ "query": "payment refund", "root": dir.to_str().unwrap() }),
            )
            .await
            .unwrap();
        let p = paths(&out);
        assert!(p[0].ends_with("b.txt"), "coverage 优先: {p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rare_terms_outweigh_common_terms() {
        // IDF：zebra 稀有（1 文件）> common 高频（3 文件）。
        let dir = tmp_dir("idf");
        std::fs::write(dir.join("zebra_file.txt"), "zebra here\n").unwrap();
        std::fs::write(dir.join("c1.txt"), "common\n").unwrap();
        std::fs::write(dir.join("c2.txt"), "common common\n").unwrap();
        std::fs::write(dir.join("c3.txt"), "common common common\n").unwrap();
        let out = RankedFind::new()
            .execute(serde_json::json!({ "query": "zebra common", "root": dir.to_str().unwrap() }))
            .await
            .unwrap();
        let p = paths(&out);
        assert!(p[0].ends_with("zebra_file.txt"), "IDF 稀有词优先: {p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn path_name_hit_gets_bonus() {
        // 路径含词（内容不含）得分高于内容单次命中。
        let dir = tmp_dir("path");
        std::fs::write(dir.join("payment_report.md"), "no keywords inside\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "payment\n").unwrap();
        let out = RankedFind::new()
            .execute(serde_json::json!({ "query": "payment", "root": dir.to_str().unwrap() }))
            .await
            .unwrap();
        let p = paths(&out);
        assert!(p[0].ends_with("payment_report.md"), "路径加成优先: {p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn evidence_capped_at_three_lines() {
        let dir = tmp_dir("evidence");
        let body = "payment\npayment\npayment\npayment\npayment\n";
        std::fs::write(dir.join("many.txt"), body).unwrap();
        let out = RankedFind::new()
            .execute(serde_json::json!({ "query": "payment", "root": dir.to_str().unwrap() }))
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let ev = v["results"][0]["evidence"].as_array().unwrap();
        assert_eq!(ev.len(), 3, "每文件证据 ≤3: {v}");
        // 展示按行号升序。
        assert_eq!(ev[0]["line"].as_u64(), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn underscore_query_splits_into_words() {
        // "db_pool" 切成 db/pool 两词；同文件同行命中两词 coverage=2。
        let dir = tmp_dir("split");
        std::fs::write(dir.join("db.rs"), "fn open_db_pool() {}\n").unwrap();
        let out = RankedFind::new()
            .execute(serde_json::json!({ "query": "db_pool", "root": dir.to_str().unwrap() }))
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["query_terms"].as_array().unwrap().len(), 2);
        assert_eq!(v["results"][0]["matched_terms"].as_u64(), Some(2));
        assert_eq!(v["results"][0]["evidence"][0]["coverage"].as_u64(), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn binary_and_oversized_are_skipped() {
        let dir = tmp_dir("skip");
        let mut blob = vec![0u8; 128];
        blob.extend_from_slice(b"needle");
        std::fs::write(dir.join("blob.bin"), &blob).unwrap();
        let out = RankedFind::new()
            .execute(serde_json::json!({ "query": "needle", "root": dir.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("\"files_searched\": 0"), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn empty_keyword_result_is_rejected() {
        let err = RankedFind::new()
            .execute(serde_json::json!({ "query": "!!! ..." }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no usable keywords"), "{err}");
    }
}
