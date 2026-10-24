//! Turn 事件广播 hub（Batch 7.2 M1b，RFC batch7_rfc_daemon_automations.md
//! §3.1/§6.2——RFC 标注的最大风险点，配套回归测试见本文件与 serve.rs）。
//!
//! 现版 serve 的 SSE 管线是单发送端：agent 经 `swap_chunk_sender` 只持有一个
//! unbounded sender，恰好一个 forwarder 消费；同一会话重入时「立即释放上一条
//! 流的发送端」直接掐断旧连接。多端共享 daemon 后，同一 turn 必须能被多个
//! 客户端同时观察（WebUI + 未来 IPC attach），因此把「agent → 唯一消费者」
//! 改成「agent → hub → N 个订阅端」：
//!
//! - agent 侧 emit 路径一行不改（core 的 `swap_chunk_sender` 仍是 unbounded
//!   mpsc，TUI 的 swap 进/出语义不受影响）；
//! - hub 内部用 `tokio::sync::broadcast` 扇出，环形缓冲容量沿用 1024；
//! - 每个订阅端仍经各自的有界 mpsc 转发给 SSE body：慢客户端截断判定
//!   （容量满 → 显式 Error 通知 → 断连）与单发送端时代完全一致；
//! - broadcast 环形缓冲只在订阅端整体落后时兜底，`Lagged` 视同截断。
//!
//! **生命周期不变量**：hub 经 [`TurnHub::pump_from`] 消费进 pumper 任务后，
//! broadcast sender 只存在于 pumper 内。pumper 随 agent 通道关闭而退出，
//! 广播随之关闭、所有订阅端看到 Closed——这是单发送端时代「drop 掉 sender
//! 即关流」的等价物，由 API 形状强制（hub 不可 Clone、pump 消费 self），
//! 不依赖调用方记得释放。

use dtcloud_code_core::agent::StreamEvent;

/// hub 环形缓冲容量（事件条数）。与 serve 的每客户端有界通道同容量——正常
/// 情况下有界通道先满（触发既有慢客户端截断策略），环形缓冲只是多端扇出的
/// 兜底窗口。
pub const TURN_EVENT_CAPACITY: usize = 1024;

/// 单个 turn 的事件广播 hub。
pub struct TurnHub {
    tx: tokio::sync::broadcast::Sender<StreamEvent>,
}

impl TurnHub {
    pub fn new() -> Self {
        let (tx, _) = tokio::sync::broadcast::channel(TURN_EVENT_CAPACITY);
        Self { tx }
    }

    /// 订阅当前 turn 的事件流。每个客户端（SSE 连接 / 未来 IPC attach 的
    /// 频道）一个接收端，互不影响。必须在 [`Self::pump_from`] 之前调用
    /// （pump 会消费 hub）。
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<StreamEvent> {
        self.tx.subscribe()
    }

    /// 消费 hub，把 agent 的 unbounded 事件流灌进广播（agent 只 emit 一次，
    /// 扇出交给 broadcast）。此后 broadcast sender 只活在返回的任务里：
    /// agent 通道关闭（turn 结束/取消）→ 任务退出 → 广播关闭 → 订阅端
    /// Closed。无订阅端时 send 失败被忽略——与单发送端时代「接收端被丢弃
    /// 后 emit 成为 no-op」的语义一致。
    pub fn pump_from(
        self,
        mut agent_rx: tokio::sync::mpsc::UnboundedReceiver<StreamEvent>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let Self { tx } = self;
            while let Some(event) = agent_rx.recv().await {
                let _ = tx.send(event);
            }
        })
    }
}

impl Default for TurnHub {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// M1b 回归（RFC §6.2）：同一 turn 的两个订阅端各自完整收到同一事件序
    /// 列——单发送端时代这是不可能的（只有一个消费者能拿到事件）。
    #[tokio::test]
    async fn broadcast_fans_out_to_all_subscribers() {
        let hub = TurnHub::new();
        let mut sub_a = hub.subscribe();
        let mut sub_b = hub.subscribe();
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        hub.pump_from(agent_rx);

        for i in 0..8 {
            agent_tx
                .send(StreamEvent::TextDelta(format!("chunk-{i}")))
                .unwrap();
        }
        agent_tx.send(StreamEvent::Done).unwrap();
        drop(agent_tx); // pumper 退出 → 广播关闭 → 订阅端 Closed

        for (name, sub) in [("a", &mut sub_a), ("b", &mut sub_b)] {
            let mut seen = Vec::new();
            while let Ok(event) = sub.recv().await {
                seen.push(event);
            }
            assert_eq!(seen.len(), 9, "subscriber {name} must see every event");
            assert!(matches!(seen.last(), Some(StreamEvent::Done)));
            assert!(matches!(&seen[0], StreamEvent::TextDelta(t) if t == "chunk-0"));
        }
    }

    /// 慢订阅端不得拖累快订阅端：一个客户端完全不读，另一个仍收全量。
    /// 这是改 broadcast 的核心动机（D3：多端同时观察同一 turn）。
    #[tokio::test]
    async fn stalled_subscriber_does_not_starve_healthy_one() {
        let hub = TurnHub::new();
        let stalled = hub.subscribe(); // 从不 recv
        let mut healthy = hub.subscribe();
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        hub.pump_from(agent_rx);

        for i in 0..32 {
            agent_tx
                .send(StreamEvent::TextDelta(format!("chunk-{i}")))
                .unwrap();
        }
        drop(agent_tx);

        let mut seen = Vec::new();
        while let Ok(event) = healthy.recv().await {
            seen.push(event);
        }
        assert_eq!(
            seen.len(),
            32,
            "healthy subscriber must be unaffected by the stalled one"
        );
        drop(stalled);
    }

    /// 订阅端落后超过环形容量 → `Lagged`（等价于慢客户端截断的兜底路径）。
    /// 用探针订阅等 pumper 灌满环形缓冲后再判定，避免与 pumper 排空速度
    /// 竞态。
    #[tokio::test]
    async fn lagged_subscriber_observes_lagged_error() {
        let hub = TurnHub::new();
        let mut lagged = hub.subscribe();
        let mut probe = hub.subscribe();
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        hub.pump_from(agent_rx);

        // 覆盖整个环形缓冲（1024）再多若干条，期间 lagged 端不消费。
        for i in 0..(TURN_EVENT_CAPACITY + 16) {
            agent_tx
                .send(StreamEvent::TextDelta(format!("x{i}")))
                .unwrap();
        }
        agent_tx.send(StreamEvent::Done).unwrap();
        drop(agent_tx);

        // 探针消费到哨兵 ⇒ pumper 已把全部事件灌进环形缓冲，lagged 端必然
        // 落后超过容量（探针事件数 > 容量）。
        loop {
            match probe.recv().await {
                Ok(StreamEvent::Done) => break,
                Ok(_) => continue,
                Err(other) => panic!("probe subscriber must not fail: {other:?}"),
            }
        }

        let first = tokio::time::timeout(Duration::from_secs(5), lagged.recv())
            .await
            .expect("recv must not hang");
        assert!(
            matches!(
                first,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_))
            ),
            "expected Lagged, got {first:?}"
        );
    }

    /// agent 通道关闭 → pumper 退出 → 广播关闭。订阅端随后 Closed（旧 SSE
    /// 连接随 turn 结束的既有语义）。
    #[tokio::test]
    async fn pumper_exits_when_agent_channel_closes() {
        let hub = TurnHub::new();
        let mut sub = hub.subscribe();
        let (agent_tx, agent_rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
        let handle = hub.pump_from(agent_rx);
        drop(agent_tx);

        tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("pumper must exit after the agent channel closes")
            .expect("pumper must not panic");
        // 广播关闭：订阅端收到 Closed 而非永久挂起。
        assert!(
            tokio::time::timeout(Duration::from_secs(5), sub.recv())
                .await
                .expect("recv must not hang")
                .is_err(),
            "closed broadcast must end the subscriber"
        );
    }
}
