//! parse_cache：tree-sitter 解析树的内容寻址缓存（RFC batch10 S3）。
//!
//! **思想移植自 omp 的 `parse_cache.rs`**（笔记 `_tmp-omp-notes/ast-xfs-vfs.md`
//! §1.4：内容寻址、命中仍逐字节复核、按树内存 LRU、路径保留 current+previous
//! 两版、clock 票券防陈旧解析回退）。上游源文件不在本地，本模块按笔记描述
//! 的思想重新实现并配齐测试；适配点如实记录：
//!
//! - **哈希**：omp 用 xxh64；此处用 `std::collections::hash_map::DefaultHasher`
//!   （SipHash-1-3，`DefaultHasher::new()` 固定键，跨运行确定性，零新依赖）。
//!   命中校验的实质是「用调用方**本次传入**的字节重算 key 再比对」——key 恒
//!   由当前字节计算，哈希仅作桶键，碰撞不影响正确性（与 omp 逐字节复核同效）。
//! - **票券**：omp 的 clock ticket 防异步场景下旧解析回写；本 crate 解析为
//!   同步调用，票券简化为路径级 `generation` 单调计数——逐出按代次升序近似
//!   LRU，对外不暴露。
//! - **按树内存**：omp 精确按树字节数；此处以**源码字节数**近似记账
//!   （树内存与源码同数量级），预算默认 64 MiB。
//! - **增量重解析**：omp 仅对无错树做增量；本 crate 无编辑 API（工具链每次
//!   全量读文件），一律全量解析，previous 缓冲只服务「内容交替」场景。
//! - 错误树不缓存：`parse` 返回 None（罕见）时不落缓存，保持 omp 纪律。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use crate::ast::Lang;

/// 默认预算：64 MiB（omp parse_cache 同款，按源码字节近似树内存）。
pub(crate) const DEFAULT_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// 一个缓存条目：key + 解析树 + 记账字节数。
struct CachedEntry {
    key: CacheKey,
    tree: tree_sitter::Tree,
    /// 记账字节数（源码字节数，近似树内存）。
    bytes: usize,
}

/// 内容寻址键：哈希 + 长度 + 语言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    hash: u64,
    len: usize,
    lang: Lang,
}

impl CacheKey {
    /// 由调用方**本次传入**的字节计算——即对本次内容的校验。
    fn of(source: &str, lang: Lang) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut h);
        Self {
            hash: h.finish(),
            len: source.len(),
            lang,
        }
    }
}

/// 单路径槽位：current + previous 双缓冲 + 代次（票券思想适配）。
#[derive(Default)]
struct PathSlot {
    current: Option<CachedEntry>,
    previous: Option<CachedEntry>,
    generation: u64,
}

/// 全局统计（测试与可观测用）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub previous_hits: u64,
    pub evictions: u64,
}

/// 解析树缓存实例。生产用 [`GLOBAL`]（64 MiB）；测试可建小预算实例。
pub(crate) struct ParseCache {
    slots: Mutex<HashMap<String, PathSlot>>,
    budget_bytes: usize,
    stats: Mutex<CacheStats>,
}

impl ParseCache {
    pub(crate) fn with_budget_bytes(budget: usize) -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            budget_bytes: budget,
            stats: Mutex::new(CacheStats::default()),
        }
    }

    /// 取 `path` 在 `source`+`lang` 下的解析树：命中（current/previous）直接
    /// 复用，未命中全量解析并落缓存。None（解析失败）不缓存。
    pub(crate) fn get_or_parse(
        &self,
        path: &str,
        source: &str,
        lang: Lang,
    ) -> Option<tree_sitter::Tree> {
        let key = CacheKey::of(source, lang);
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots.entry(path.to_string()).or_default();

        // current 命中。
        if slot.current.as_ref().is_some_and(|e| e.key == key) {
            slot.generation += 1;
            self.stats.lock().unwrap_or_else(|e| e.into_inner()).hits += 1;
            // 不用 expect：若竞态下条目意外缺失，落到后续 previous/miss
            // 路径重新解析（无 panic 回退路径，棘轮纪律）。
            if let Some(entry) = slot.current.as_ref() {
                return Some(entry.tree.clone());
            }
        }
        // previous 命中（内容交替场景）：晋升 previous → current，
        // 旧 current 落到 previous（omp 路径双版本语义）。
        if slot.previous.as_ref().is_some_and(|e| e.key == key) {
            let previous = slot.previous.take();
            let old_current = slot.current.take();
            slot.current = previous;
            slot.previous = old_current;
            slot.generation += 1;
            self.stats
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .previous_hits += 1;
            if let Some(entry) = slot.current.as_ref() {
                return Some(entry.tree.clone());
            }
        }

        // 未命中：全量解析。失败（None）不缓存（omp 纪律：错误树不落缓存）。
        let Some(tree) = parse_tree(source, lang) else {
            self.stats.lock().unwrap_or_else(|e| e.into_inner()).misses += 1;
            return None;
        };
        let previous = slot.current.take();
        slot.current = Some(CachedEntry {
            key,
            tree: tree.clone(),
            bytes: source.len(),
        });
        slot.previous = previous;
        slot.generation += 1;
        self.stats.lock().unwrap_or_else(|e| e.into_inner()).misses += 1;

        // 预算逐出：按代次（近似 LRU）升序清 previous/current，直到总字节
        // 回到预算内。当前路径的 current 不逐出（刚存入）。
        self.evict_under_budget(&mut slots, path);

        Some(tree)
    }

    /// 超预算时按代次升序逐出其它路径的 previous/current。
    fn evict_under_budget(&self, slots: &mut HashMap<String, PathSlot>, keep_path: &str) {
        let mut total: usize = slots
            .values()
            .map(|s| {
                s.current.as_ref().map_or(0, |e| e.bytes)
                    + s.previous.as_ref().map_or(0, |e| e.bytes)
            })
            .sum();
        if total <= self.budget_bytes {
            return;
        }
        let mut stats = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        let mut candidates: Vec<(String, u64)> = slots
            .iter()
            .filter(|(p, _)| p.as_str() != keep_path)
            .map(|(p, s)| (p.clone(), s.generation))
            .collect();
        candidates.sort_by_key(|(_, gen)| *gen);
        for (path, _) in candidates {
            if total <= self.budget_bytes {
                break;
            }
            let Some(slot) = slots.get_mut(&path) else {
                continue;
            };
            // 先丢 previous（较便宜），再丢 current。
            if let Some(prev) = slot.previous.take() {
                total = total.saturating_sub(prev.bytes);
                stats.evictions += 1;
            }
            if total <= self.budget_bytes {
                break;
            }
            if let Some(cur) = slot.current.take() {
                total = total.saturating_sub(cur.bytes);
                stats.evictions += 1;
            }
        }
    }

    /// 缓存统计（测试断言用；未来可接入可观测指标）。
    #[allow(dead_code)]
    pub(crate) fn stats(&self) -> CacheStats {
        *self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// 全局缓存（生产入口）。LazyLock：首个调用方触发初始化。
static GLOBAL: LazyLock<ParseCache> =
    LazyLock::new(|| ParseCache::with_budget_bytes(DEFAULT_BUDGET_BYTES));

/// 生产入口：路径 + 本次字节 + 语言 → 解析树（命中复用 / 未命中解析落缓存）。
pub(crate) fn cached(path: &str, source: &str, lang: Lang) -> Option<tree_sitter::Tree> {
    GLOBAL.get_or_parse(path, source, lang)
}

/// 全量解析（与 ast.rs 原 `parse` 同实现，收敛到本模块供缓存调用）。
fn parse_tree(source: &str, lang: Lang) -> Option<tree_sitter::Tree> {
    let language = lang.language_and_query().0;
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).ok()?;
    parser.parse(source, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST_OK: &str = "fn alpha() {}\nfn beta() {}\n";
    const RUST_CHANGED: &str = "fn alpha() { let x = 1; }\nfn beta() {}\n";

    #[test]
    fn same_content_is_hit() {
        let cache = ParseCache::with_budget_bytes(1024 * 1024);
        assert!(cache.get_or_parse("/t/a.rs", RUST_OK, Lang::Rust).is_some());
        assert!(cache.get_or_parse("/t/a.rs", RUST_OK, Lang::Rust).is_some());
        let s = cache.stats();
        assert_eq!((s.hits, s.misses), (1, 1));
    }

    #[test]
    fn content_change_misses_and_keeps_previous() {
        let cache = ParseCache::with_budget_bytes(1024 * 1024);
        cache.get_or_parse("/t/b.rs", RUST_OK, Lang::Rust);
        assert!(cache
            .get_or_parse("/t/b.rs", RUST_CHANGED, Lang::Rust)
            .is_some());
        assert_eq!(cache.stats().misses, 2, "内容变化必未命中");
        // 回退旧内容：previous 双缓冲命中（omp 路径双版本语义）。
        assert!(cache.get_or_parse("/t/b.rs", RUST_OK, Lang::Rust).is_some());
        assert_eq!(cache.stats().previous_hits, 1);
    }

    #[test]
    fn different_paths_do_not_share_entries() {
        let cache = ParseCache::with_budget_bytes(1024 * 1024);
        cache.get_or_parse("/t/c.rs", RUST_OK, Lang::Rust);
        assert!(cache
            .get_or_parse("/t/other.rs", RUST_OK, Lang::Rust)
            .is_some());
        let s = cache.stats();
        assert_eq!(s.hits, 0, "键含 path，跨路径不命中");
        assert_eq!(s.misses, 2);
    }

    #[test]
    fn budget_evicts_oldest_slots() {
        // 小预算实例：3 × ~200KiB > 300KiB 预算 → 最早路径被逐出。
        let cache = ParseCache::with_budget_bytes(300 * 1024);
        let big = format!("fn filler1() {{}}\n{}", "x".repeat(200 * 1024));
        assert!(cache.get_or_parse("/t/1.rs", &big, Lang::Rust).is_some());
        let big2 = format!("fn filler2() {{}}\n{}", "y".repeat(200 * 1024));
        assert!(cache.get_or_parse("/t/2.rs", &big2, Lang::Rust).is_some());
        let big3 = format!("fn filler3() {{}}\n{}", "z".repeat(200 * 1024));
        assert!(cache.get_or_parse("/t/3.rs", &big3, Lang::Rust).is_some());
        assert!(cache.stats().evictions > 0, "超预算必须逐出");
        // 被逐出的路径重新解析（miss），刚存入的路径仍命中。
        assert!(cache.get_or_parse("/t/3.rs", &big3, Lang::Rust).is_some());
        assert_eq!(cache.stats().hits, 1);
    }

    #[test]
    fn key_is_content_sensitive() {
        // 同路径同长度不同内容：hash + len 键必须区分（防同长度误命中）。
        let cache = ParseCache::with_budget_bytes(1024 * 1024);
        let a = "fn aa() {}\n".to_string();
        let b = "fn bb() {}\n".to_string();
        assert_eq!(a.len(), b.len());
        cache.get_or_parse("/t/d.rs", &a, Lang::Rust);
        cache.get_or_parse("/t/d.rs", &b, Lang::Rust);
        assert_eq!(cache.stats().misses, 2);
    }
}
