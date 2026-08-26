//! 并行写入冲突锁（文件级，进程内）。
//!
//! serve 多会话 / 并行 subagent 场景下，多个 agent 可能同时改写同一文件并
//! 互相覆盖。本模块提供**瞬时写锁**：写类工具（write_file / edit_file /
//! apply_patch / move_file / search_replace）执行前对 `extract_write_paths`
//! 提取的路径逐一 `try_lock`，已被其他会话占用的文件返回冲突错误（模型
//! 可见、可据此协调）；工具执行完成（含取消）后经 RAII guard 释放。
//!
//! 设计取舍：
//! - 进程内锁：覆盖 serve/TUI/subagent 同进程并行；跨进程同时改同一仓库
//!   的场景登记为技术债（可后续用 git 锁或文件锁扩展）。
//! - 瞬时语义：写完即释放，不长期占用；`try_lock` 不阻塞等待（避免死锁），
//!   冲突直接让模型感知并决定重试/协调。
//! - 同一 owner 对同一文件可重入（同一 turn 内连续编辑同一文件不被误判）。
//! - Registry 是可注入实例：生产路径用 [`global`]，测试各自建独立实例，
//!   避免并行测试共享全局状态互相串扰。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// path → owner（owner = 会话 id，同会话内可重入）。
#[derive(Debug, Default)]
pub struct FileLockRegistry {
    map: Mutex<HashMap<PathBuf, String>>,
}

impl FileLockRegistry {
    fn new() -> Self {
        Self::default()
    }

    /// 尝试获取一组路径的写锁。任一路径已被其他 owner 占用即整体失败
    /// （已获取的锁先回滚，保持原子语义），并返回冲突详情。
    pub fn try_lock(&self, owner: &str, paths: &[PathBuf]) -> Result<(), String> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        let mut acquired: Vec<PathBuf> = Vec::new();
        for path in paths {
            match map.get(path).cloned() {
                Some(existing) if existing != owner => {
                    // 冲突：回滚已获取的锁后报错。
                    for p in &acquired {
                        map.remove(p);
                    }
                    return Err(format!(
                        "文件 {} 正被另一会话/任务修改（占用者：{existing}）。\
                         为避免互相覆盖，请稍后重试，或先与占用方协调。",
                        path.display()
                    ));
                }
                _ => {
                    map.insert(path.clone(), owner.to_string());
                    acquired.push(path.clone());
                }
            }
        }
        Ok(())
    }

    /// 释放一组路径的写锁（仅当 owner 匹配；不匹配视为已过期，静默跳过）。
    pub fn release(&self, owner: &str, paths: &[PathBuf]) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        for path in paths {
            if map.get(path).map(String::as_str) == Some(owner) {
                map.remove(path);
            }
        }
    }
}

/// 进程级共享注册表（生产路径）。
static GLOBAL: OnceLock<FileLockRegistry> = OnceLock::new();

pub fn global() -> &'static FileLockRegistry {
    GLOBAL.get_or_init(FileLockRegistry::new)
}

/// RAII 写锁守卫：作用域结束（含错误/取消路径）自动释放。
#[derive(Debug)]
pub struct LockGuard<'a> {
    registry: &'a FileLockRegistry,
    owner: String,
    paths: Vec<PathBuf>,
}

impl<'a> LockGuard<'a> {
    /// 在指定注册表上尝试加锁；失败返回 Err（冲突信息）。
    /// 成功后 guard 持有锁，drop 释放。
    pub fn acquire(
        registry: &'a FileLockRegistry,
        owner: &str,
        paths: Vec<PathBuf>,
    ) -> Result<Self, String> {
        registry.try_lock(owner, &paths)?;
        Ok(Self {
            registry,
            owner: owner.to_string(),
            paths,
        })
    }
}

impl Drop for LockGuard<'_> {
    fn drop(&mut self) {
        self.registry.release(&self.owner, &self.paths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn lock_and_release_roundtrip() {
        let registry = FileLockRegistry::new();
        let paths = vec![p("src/a.rs"), p("src/b.rs")];
        let guard = LockGuard::acquire(&registry, "session-1", paths.clone()).unwrap();
        // 同 owner 可重入。
        LockGuard::acquire(&registry, "session-1", vec![p("src/a.rs")]).unwrap();
        drop(guard);
        // 释放后其他 owner 可获取。
        LockGuard::acquire(&registry, "session-2", paths).unwrap();
    }

    #[test]
    fn conflicting_owner_rejected_atomically() {
        let registry = FileLockRegistry::new();
        let paths = vec![p("src/a.rs"), p("src/b.rs")];
        let _g1 = LockGuard::acquire(&registry, "session-1", paths.clone()).unwrap();
        // session-2 试图获取同一组：a.rs 已占用 → 失败，且 b.rs 不应被部分获取。
        let err = LockGuard::acquire(&registry, "session-2", paths).unwrap_err();
        assert!(err.contains("占用者"), "got: {err}");
        // 原子性：b.rs 未被 session-2 拿到 → session-1 仍持有。
        assert!(
            LockGuard::acquire(&registry, "session-1", vec![p("src/b.rs")]).is_ok(),
            "original owner must keep its locks"
        );
    }

    #[test]
    fn release_ignores_wrong_owner() {
        let registry = FileLockRegistry::new();
        let paths = vec![p("src/a.rs")];
        let g1 = LockGuard::acquire(&registry, "session-1", paths.clone()).unwrap();
        // 错误 owner 释放无效。
        registry.release("session-2", &paths);
        assert!(LockGuard::acquire(&registry, "session-2", paths.clone()).is_err());
        // 正确 owner 释放后生效。
        drop(g1);
        assert!(LockGuard::acquire(&registry, "session-2", paths).is_ok());
    }
}
