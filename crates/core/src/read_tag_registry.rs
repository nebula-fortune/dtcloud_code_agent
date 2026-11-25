//! read_file 输出尾部的 content-tag 登记（RFC batch9 T3）。
//!
//! 进程级有界 LRU：path → 该路径最近一次 read_file 计算出的 tag。用途：
//! edit_file / apply_patch 的 `expect_tag` 失配时，若传来的 tag 命中
//! **另一个**路径，错误文案直接指出「这个 tag 属于文件 X」——把「拿错了
//! 文件的标签」与「同文件过期读」两种失配区分开，模型一步到位修正。
//!
//! 语义边界（有意取舍，见 batch9 RFC §3 T3）：
//! - 进程级共享：tag 以 path 为域（同内容不同路径 → 不同 tag），跨会话
//!   同 path 无冲突；B 会话能享受 A 会话的归属提示属增益而非泄漏——
//!   tag 本就会随 read 输出暴露给模型。
//! - 不做会话清屏：turn 边界不失效，跨 turn 残留只影响「归属提示」的
//!   准确性（指向较早读过的文件），不影响陈旧校验的正确性。
//! - 不做旧快照 remap（batch8 S3 已留位 `[agent].expect_tag_remap`）。

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

/// 容量上限：满时逐出最早登记的路径。256 足够覆盖单次任务的活跃读集。
const CAPACITY: usize = 256;

static REGISTRY: OnceLock<Mutex<LruRegistry>> = OnceLock::new();

fn registry() -> &'static Mutex<LruRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(LruRegistry::new()))
}

struct LruRegistry {
    /// path → 最新 tag。
    map: HashMap<String, u32>,
    /// 登记顺序（队首最旧），用于容量逐出与「最近读的路径」判定。
    order: VecDeque<String>,
}

impl LruRegistry {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn record(&mut self, path: &str, tag: u32) {
        if self.map.contains_key(path) {
            // 重读同路径：更新值并移到队尾（最近）。
            self.map.insert(path.to_string(), tag);
            if let Some(pos) = self.order.iter().position(|p| p == path) {
                self.order.remove(pos);
            }
            self.order.push_back(path.to_string());
            return;
        }
        self.map.insert(path.to_string(), tag);
        self.order.push_back(path.to_string());
        if self.map.len() > CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
    }

    /// 返回「当前 tag 恰为 `tag` 的最近登记路径」（从队尾向队首找）。
    /// 多路径同 tag 时返回最近读的那个。
    fn owner_of(&self, tag: u32) -> Option<String> {
        self.order
            .iter()
            .rev()
            .find(|p| self.map.get(*p) == Some(&tag))
            .cloned()
    }
}

/// 登记一次 read：`read_file` 在输出尾部计算 tag 后调用。
pub fn record(path: &str, tag: u32) {
    if let Ok(mut reg) = registry().lock() {
        reg.record(path, tag);
    }
}

/// 查询 `tag` 的归属路径（无登记或未命中返回 None）。锁内只做查找，
/// 不跨 await 持锁。
pub fn owner_of(tag: u32) -> Option<String> {
    registry().lock().ok()?.owner_of(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 并行测试共用进程级 registry：每个用例用独立 tag 值避免互扰。
    #[test]
    fn record_and_lookup_round_trip() {
        let tag = 0x7E57_0001;
        record("/tmp/rt/a.txt", tag);
        assert_eq!(owner_of(tag).as_deref(), Some("/tmp/rt/a.txt"));
        // 未知 tag：None。
        assert_eq!(owner_of(0x7E57_9999), None);
    }

    #[test]
    fn reread_updates_tag_and_recency() {
        let path = "/tmp/rt/b.txt";
        record(path, 0x7E57_0002);
        record(path, 0x7E57_0003);
        assert_eq!(owner_of(0x7E57_0002), None, "旧 tag 不再归属");
        assert_eq!(owner_of(0x7E57_0003).as_deref(), Some(path));
    }

    #[test]
    fn eviction_drops_oldest_beyond_capacity() {
        // 灌满 CAPACITY + 若干，最早的被逐出。
        let base = 0x7E57_1000;
        for i in 0..(CAPACITY + 10) {
            record(&format!("/tmp/rt/evict/{i}.txt"), base + i as u32);
        }
        assert_eq!(owner_of(base), None, "最旧 10 个被逐出");
        assert_eq!(
            owner_of(base + (CAPACITY + 9) as u32).as_deref(),
            Some("/tmp/rt/evict/265.txt")
        );
    }
}
