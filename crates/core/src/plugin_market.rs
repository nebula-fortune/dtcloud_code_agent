//! 插件市场：索引源发现层（对标 Harness `ctx.pluginMarket` 的"用户可配置
//! 索引源 + 校验 + 安装管道"形态，见 docs/capability-seams.zh.md）。
//!
//! 职责边界刻意收窄：索引只负责**发现**（名字→git URL 的解析 + 目录浏览），
//! 安装仍走既有 [`crate::plugin_install`] 的 git clone 管道——市场层不下载
//! 代码，不执行索引内容，无供应链面扩大。
//!
//! 索引格式（`{version, plugins:[{name,description,url,tags?,official?}]}`，
//! version==1）完全由用户配置的 `index_url` 提供（`[plugin_market]` 段），
//! 无内置默认源——机制自洽且零中心化依赖。缓存沿用 gateway_probe 的模式：
//! 数据目录 JSON + TTL（默认 1h，可配），TTL 内 list/install 零网络。
//!
//! 所有失败静默降级为"市场不可用"（CLI 打印原因，退出非零由调用方决定），
//! 不阻塞与索引无关的 git-url 直接安装。

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::util::paths::dtcloud_data_dir;

/// 索引里的一条插件记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketEntry {
    /// 插件名（`plugin install <name>` 的解析键；同时是 git clone 的
    /// 目录名，须为合法目录名——非法名在解析时被拒）。
    pub name: String,
    /// 一句话描述（market 列表展示用）。
    #[serde(default)]
    pub description: String,
    /// git 仓库 URL（交给既有 install 管道）。
    pub url: String,
    /// 任意标签（展示/过滤用，市场层不解释语义）。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 官方标记（展示用）。
    #[serde(default)]
    pub official: bool,
}

/// 索引文档。version 校验拒绝不认识的格式（结构演进时向上兼容新版由
/// 调用方提示更新 CLI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketIndex {
    pub version: u32,
    #[serde(default)]
    pub plugins: Vec<MarketEntry>,
}

/// 当前支持的索引格式版本。
pub const INDEX_VERSION: u32 = 1;
/// 缓存文件名（数据目录下，按 index_url 分桶，同 gateway_probe 模式）。
const CACHE_FILE: &str = "plugin_market_cache.json";

/// 索引缓存条目（含拉取时间与来源 URL）。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    fetched_at: u64,
    index: MarketIndex,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 解析索引 JSON：version 必须匹配，插件名必须合法（非空、不含路径分隔符、
/// 不以点开头——名字会用作 clone 目录名，防路径穿越）。非法条目跳过并
/// 返回原因列表（不整体拒绝——部分坏条目不该炸掉整个目录）。
pub fn parse_index(raw: &str) -> Result<(MarketIndex, Vec<String>), String> {
    let index: MarketIndex =
        serde_json::from_str(raw).map_err(|e| format!("索引 JSON 解析失败: {e}"))?;
    if index.version != INDEX_VERSION {
        return Err(format!(
            "索引版本 {} 不受支持（本 CLI 支持 v{INDEX_VERSION}）",
            index.version
        ));
    }
    let mut kept = Vec::with_capacity(index.plugins.len());
    let mut rejected = Vec::new();
    for entry in index.plugins {
        if entry.name.is_empty()
            || entry.name.starts_with('.')
            || entry
                .name
                .chars()
                .any(|c| c == '/' || c == '\\' || c == '\0')
        {
            rejected.push(format!("{}（名字非法）", entry.name));
            continue;
        }
        if entry.url.is_empty() {
            rejected.push(format!("{}（url 为空）", entry.name));
            continue;
        }
        kept.push(entry);
    }
    Ok((
        MarketIndex {
            version: index.version,
            plugins: kept,
        },
        rejected,
    ))
}

/// 读缓存；TTL 过期或来源 URL 不一致时返回 None。
async fn load_cache(index_url: &str, ttl_secs: u64) -> Option<MarketIndex> {
    let dir = dtcloud_data_dir()?;
    let path = dir.join(CACHE_FILE);
    let map: HashMap<String, CacheEntry> =
        serde_json::from_str(&tokio::fs::read_to_string(path).await.ok()?).ok()?;
    let hit = map.get(index_url)?;
    if now_secs() > hit.fetched_at.saturating_add(ttl_secs) {
        return None;
    }
    Some(hit.index.clone())
}

/// 写缓存（按 index_url 分桶，原子写）。
async fn save_cache(index_url: &str, index: &MarketIndex) {
    let Some(dir) = dtcloud_data_dir() else {
        return;
    };
    let path = dir.join(CACHE_FILE);
    let mut map: HashMap<String, CacheEntry> = tokio::fs::read_to_string(&path)
        .await
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    map.insert(
        index_url.to_string(),
        CacheEntry {
            fetched_at: now_secs(),
            index: index.clone(),
        },
    );
    if let Ok(json) = serde_json::to_string(&map) {
        let tmp = path.with_extension("json.tmp");
        if tokio::fs::write(&tmp, json).await.is_ok()
            && tokio::fs::rename(&tmp, &path).await.is_ok()
        {
            return;
        }
    }
    tracing::debug!("plugin market: cache write skipped");
}

/// 拉取索引（TTL 内走缓存），返回 `(index, from_cache)`。
pub async fn load_index(index_url: &str, ttl_secs: u64) -> Result<(MarketIndex, bool), String> {
    if let Some(index) = load_cache(index_url, ttl_secs).await {
        return Ok((index, true));
    }
    let client = reqwest::Client::builder()
        .build()
        .map_err(|e| format!("HTTP client 构建失败: {e}"))?;
    let resp = client
        .get(index_url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("索引源不可达（{index_url}）: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("索引源返回 {}", resp.status()));
    }
    let raw = resp
        .text()
        .await
        .map_err(|e| format!("索引响应读取失败: {e}"))?;
    let (index, rejected) = parse_index(&raw)?;
    if !rejected.is_empty() {
        tracing::debug!(
            "plugin market: {} 条索引记录被拒: {}",
            rejected.len(),
            rejected.join("; ")
        );
    }
    save_cache(index_url, &index).await;
    Ok((index, false))
}

/// 按名解析（大小写不敏感）；未命中返回 None。
pub fn resolve<'a>(index: &'a MarketIndex, name: &str) -> Option<&'a MarketEntry> {
    index
        .plugins
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "version": 1,
        "plugins": [
            {"name": "dtcloud-kit", "description": "DTCloud 工具集", "url": "https://example.com/a.git", "tags": ["dtcloud"], "official": true},
            {"name": "rust-review", "description": "Rust 评审", "url": "https://example.com/b.git"},
            {"name": "../evil", "description": "路径穿越", "url": "https://example.com/c.git"},
            {"name": "no-url", "description": "缺 url", "url": ""}
        ]
    }"#;

    #[test]
    fn parse_keeps_valid_rejects_malicious() {
        let (index, rejected) = parse_index(SAMPLE).expect("parse");
        assert_eq!(index.plugins.len(), 2, "合法条目保留");
        assert_eq!(rejected.len(), 2, "非法条目被拒且不炸全局");
        assert!(rejected[0].contains("路径穿越") || rejected[0].contains("名字非法"));
    }

    #[test]
    fn parse_rejects_unknown_version() {
        let raw = r#"{"version": 99, "plugins": []}"#;
        let err = parse_index(raw).expect_err("version mismatch must fail");
        assert!(err.contains("不受支持"));
    }

    #[test]
    fn resolve_is_case_insensitive() {
        let (index, _) = parse_index(SAMPLE).expect("parse");
        assert_eq!(
            resolve(&index, "DTCLOUD-KIT").map(|e| e.url.as_str()),
            Some("https://example.com/a.git")
        );
        assert!(resolve(&index, "missing").is_none());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn cache_roundtrip_and_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".dtcloud-code")).unwrap();
        let prev = std::env::var("HOME").ok();
        std::env::set_var("HOME", &home);
        let url = "https://market.example/index.json";
        let (index, _) = parse_index(SAMPLE).expect("parse");

        save_cache(url, &index).await;
        let hit = load_cache(url, 3600).await;
        assert_eq!(hit.as_ref(), Some(&index), "TTL 内命中");
        let expired = {
            // 直接读缓存文件验证 TTL 逻辑：把 fetched_at 改到过去。
            let path = home.join(".dtcloud-code").join(CACHE_FILE);
            let mut map: HashMap<String, CacheEntry> =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            map.get_mut(url).unwrap().fetched_at = now_secs() - 3601;
            std::fs::write(&path, serde_json::to_string(&map).unwrap()).unwrap();
            load_cache(url, 3600).await
        };
        assert_eq!(expired, None, "TTL 过期作废");
        assert_eq!(
            load_cache("https://other.example/i.json", 3600).await,
            None,
            "不同源不混用"
        );

        match prev {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
    }
}
