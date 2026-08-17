//! 通用后台批处理 drain 循环。
//!
//! `log_batch`（quota/capability JSONL 追加）与 `agent::batcher`（session
//! SQLite 批量写）此前各自维护一份逐行同构的 biased-select 循环；本模块
//! 抽出公共骨架，调用方只提供通道元素类型与同步 flush 闭包：
//! - 收到元素后先 `try_recv` 批量收满阈值再考虑落盘（防洪峰饥饿定时器）；
//! - 阈值（[`BATCH_THRESHOLD`]）或间隔 tick（[`BATCH_INTERVAL_MS`]）先到
//!   者触发 flush；
//! - `BatchCmd::Flush` 往返标记保证 ack 之前的数据已落盘（turn 边界
//!   确定性，quota 检查依赖）；
//! - flush 体在 `spawn_blocking` 上执行（底层是同步文件/SQLite I/O），
//!   join 被 await 以维持顺序，但错误由闭包自行 warn；
//! - 取消令牌（AGENTS.md 约定）：token 触发时 flush 余量后退出。当前两
//!   个调用方都是进程级单例、随进程退出，没有取消 owner——token 作为
//!   钩子传入，供未来有生命周期的调用方使用。

use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Flush 触发阈值：32 条先到先 flush。
pub(crate) const BATCH_THRESHOLD: usize = 32;
/// Flush 触发间隔：50 ms。
pub(crate) const BATCH_INTERVAL_MS: u64 = 50;

/// 通道命令：普通元素，或 flush-then-ack 往返标记。
pub(crate) enum BatchCmd<T> {
    Item(T),
    /// flush 所有先于本标记入队的数据后 ack（保证落盘顺序）。
    Flush(oneshot::Sender<()>),
}

/// 在当前 runtime 上启动 drain 循环（生产路径：`#[tokio::main]` 的进程
/// runtime）。`flush` 是同步闭包，循环内部经 `spawn_blocking` 调用。
pub(crate) fn spawn_drain_loop<T, F>(
    rx: mpsc::UnboundedReceiver<BatchCmd<T>>,
    cancel: CancellationToken,
    flush: F,
) where
    T: Send + 'static,
    F: Fn(Vec<T>) + Send + Sync + 'static,
{
    #[cfg(not(test))]
    tokio::spawn(drain_loop(rx, cancel, Arc::new(flush)));

    // 测试：#[tokio::test] 的 runtime 随用例销毁，先到者的 drain 任务会
    // 陪葬并悄悄关闭通道（曾致后续测试 10s 超时）。统一挂到一个活整个
    // 测试进程的专用 runtime 上——两个调用方此前各建一个 1 线程 runtime，
    // 现在共享同一个。
    #[cfg(test)]
    {
        static TEST_RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        let rt = TEST_RT.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .expect("test batch-drain runtime must build")
        });
        rt.spawn(drain_loop(rx, cancel, Arc::new(flush)));
    }
}

async fn drain_loop<T, F>(
    mut rx: mpsc::UnboundedReceiver<BatchCmd<T>>,
    cancel: CancellationToken,
    flush: Arc<F>,
) where
    T: Send + 'static,
    F: Fn(Vec<T>) + Send + Sync + 'static,
{
    let mut buffer: Vec<T> = Vec::with_capacity(BATCH_THRESHOLD);
    let mut interval = tokio::time::interval(Duration::from_millis(BATCH_INTERVAL_MS));
    // Skip catches up if the runtime falls behind — better to coalesce than
    // to fire in a tight loop.
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            // Bias: prefer receiving over ticking so a flood of items
            // doesn't starve the timer.
            biased;
            maybe = rx.recv() => {
                match maybe {
                    Some(BatchCmd::Item(item)) => {
                        buffer.push(item);
                        // Drain anything else already queued before
                        // scheduling a flush — bounded so a long idle period
                        // can't drain forever. A queued Flush is honoured
                        // inline so its ack stays ordered after the items
                        // that preceded it.
                        while buffer.len() < BATCH_THRESHOLD {
                            match rx.try_recv() {
                                Ok(BatchCmd::Item(item)) => buffer.push(item),
                                Ok(BatchCmd::Flush(ack)) => {
                                    flush_now(&mut buffer, &flush).await;
                                    let _ = ack.send(());
                                }
                                Err(_) => break,
                            }
                        }
                        if buffer.len() >= BATCH_THRESHOLD {
                            flush_now(&mut buffer, &flush).await;
                        }
                    }
                    Some(BatchCmd::Flush(ack)) => {
                        flush_now(&mut buffer, &flush).await;
                        let _ = ack.send(());
                    }
                    None => {
                        // Sender side closed — process is exiting. Flush
                        // whatever's left and stop.
                        flush_now(&mut buffer, &flush).await;
                        break;
                    }
                }
            }
            _ = cancel.cancelled() => {
                flush_now(&mut buffer, &flush).await;
                break;
            }
            _ = interval.tick() => {
                flush_now(&mut buffer, &flush).await;
            }
        }
    }
}

/// Flush the buffer via `spawn_blocking` — flush 闭包是同步 I/O。
async fn flush_now<T, F>(buffer: &mut Vec<T>, flush: &Arc<F>)
where
    T: Send + 'static,
    F: Fn(Vec<T>) + Send + Sync + 'static,
{
    if buffer.is_empty() {
        return;
    }
    let items = std::mem::take(buffer);
    let flush = Arc::clone(flush);
    let join = tokio::task::spawn_blocking(move || flush(items));
    let _ = join.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancel_token_flushes_buffer_then_loop_exits() {
        let (tx, rx) = mpsc::unbounded_channel::<BatchCmd<u32>>();
        let cancel = CancellationToken::new();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        spawn_drain_loop(rx, cancel.clone(), move |items| {
            sink.lock().unwrap().extend(items);
        });

        for i in 0..3 {
            tx.send(BatchCmd::Item(i)).unwrap();
        }
        cancel.cancel();

        // 余量必须被 flush。
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < 3 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "cancel must flush buffered items"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // 循环退出 → receiver 被 drop → 后续 send 失败（轮询等 drop 生效）。
        let mut exited = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if tx.send(BatchCmd::Item(99)).is_err() {
                exited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(exited, "drain loop must stop after cancellation");
        assert!(!seen.lock().unwrap().contains(&99));
    }
}
