//! Schema 灰度打点（Batch 7.1 切片 3c，RFC §4.5）：`Agent::tools_snapshot()`
//! 每次装配请求级工具目录时追加一行 JSONL（工具数 / schema 字节数 /
//! MCP 启用面），仿 quota_log 的 append-only 形态，无 SQLite、无锁竞争。
//!
//! 用途：codemode 默认开启评审（红线：默认开启永不自动翻）的 before/after
//! 数据来源——≥20 MCP 工具评测集 × 3 轮，验收 ≥50% schema token 降幅。

use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Mutex;

/// 一条打点记录：一次 `tools_snapshot()` 装配的目录规模快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchemaMetricsEntry {
    pub ts: chrono::DateTime<chrono::Utc>,
    /// 请求级目录的工具数（含 MCP 按需披露合并）。
    pub tool_count: usize,
    /// 目录序列化字节数（schema token 占用的直接代理）。
    pub schema_bytes: usize,
    /// MCP 按需披露启用中的 server 数（无披露层时 0）。
    pub mcp_enabled: usize,
}

/// Append-only JSONL 打点器。写入失败静默降级（遥测不得影响主流程）。
pub struct SchemaMetricsLog {
    writer: Mutex<Option<BufWriter<File>>>,
    #[allow(dead_code)]
    path: PathBuf,
}

impl SchemaMetricsLog {
    /// 打开（或创建）打点文件；不可写路径（如 `/dev/null` 已可打开但
    /// 写入无意义）时 writer 仍建立，错误延后到 record 静默丢弃。
    pub fn open(path: PathBuf) -> Self {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self {
            writer: Mutex::new(file.map(BufWriter::new)),
            path,
        }
    }

    /// 追加一条快照记录。文件不可用时为 no-op。
    pub fn record(&self, tool_count: usize, schema_bytes: usize, mcp_enabled: usize) {
        let entry = SchemaMetricsEntry {
            ts: chrono::Utc::now(),
            tool_count,
            schema_bytes,
            mcp_enabled,
        };
        let line = match serde_json::to_string(&entry) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut guard = match self.writer.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(w) = guard.as_mut() {
            let _ = writeln!(w, "{line}");
            // 每条即刷：低频（turn 级）写路径，换取崩溃/测试下不丢行。
            let _ = w.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_appends_readable_jsonl() {
        let dir =
            std::env::temp_dir().join(format!("dtcode-schema-metrics-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("schema_usage.jsonl");
        let log = SchemaMetricsLog::open(path.clone());
        log.record(3, 1200, 2);
        log.record(5, 2048, 1);
        let content = std::fs::read_to_string(&path).expect("read log");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2, "two records: {content}");
        let first: SchemaMetricsEntry = serde_json::from_str(lines[0]).expect("entry deserializes");
        assert_eq!(first.tool_count, 3);
        assert_eq!(first.schema_bytes, 1200);
        assert_eq!(first.mcp_enabled, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_path_is_silent_noop() {
        // 不存在的目录 → open 失败 → record 为 no-op，不得 panic。
        // 旧写法用 "Z:\\..." 字面量：Windows 上是缺失盘符路径，Linux 上却是
        // 一个合法的相对文件名——测试会在 crates/core/ 下留下垃圾文件（open
        // 成功，断言静默通过）。改用 temp 下必然不存在的子目录，双平台语义
        // 一致：父目录缺失 ⇒ open 失败（open 不创建父目录）。
        let dir = std::env::temp_dir().join(format!(
            "dtcloud-schema-metrics-missing-{}",
            std::process::id()
        ));
        let log = SchemaMetricsLog::open(dir.join("schema_usage.jsonl"));
        log.record(1, 2, 0);
    }
}
