//! Prompt-cache 空闲预热(`[agent].cache_warming`,默认关)。
//!
//! 动机:Anthropic 显式断点(!114)建立的前缀缓存有 5 分钟 TTL,用户
//! 中途离开几分钟后回来,首个 turn 要按 1.25× 溢价全量重建写入。pi/omp
//! 均做空闲预热:turn 结束后空闲期间周期性发一个 **同前缀、max_tokens=1**
//! 的保活请求,把缓存按 0.1× 读价续命。
//!
//! 成本模型(需如实告知用户,见 README):
//! - 每次预热 ≈ 上下文 × 0.1× 读价(命中时);缓存已失效时退化为
//!   1.25× 写入(比不预热更贵)——因此预热间隔取 240s(TTL 内)。
//! - 生成侧被 `max_tokens=1` 压死。
//! - 空闲超过 8 轮(约 32 分钟)后停止:用户大概率已离开,续命无意义。
//!
//! 安全阀:
//! - **代数守卫**:turn 开始时 bump `Agent.turn_generation`;预热任务
//!   每轮发送前核对代数,新 turn(前缀已变)立即退出;
//! - 前缀保真:messages/tools 快照与真实 turn 的请求构造完全一致
//!   (`Agent::tools_snapshot`),否则预热自身 miss 反而付 1.25×;
//! - extended thinking 开启时跳过(thinking 参数影响缓存键且预算 token
//!   昂贵,待后续切片解决);
//! - 上下文 < 4096 token 不预热(收益低于最小可缓存粒度,不值得发请求)。

use crate::provider::{Provider, Request};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// 预热间隔:略低于 5 分钟 TTL,给调度抖动留余量。
pub(crate) const WARM_INTERVAL: Duration = Duration::from_secs(240);
/// 最大预热轮数(约 32 分钟空闲后放弃)。
pub(crate) const MAX_WARM_ROUNDS: u32 = 8;
/// 触发下限:低于此值的上下文缓存收益可忽略。
pub(crate) const MIN_WARMABLE_PROMPT_TOKENS: u32 = 4096;

/// 构造预热请求:同前缀(messages/tools/model 与真实 turn 一致),
/// `max_tokens=1`、无 reasoning effort(thinking 用户在上游被跳过)。
pub(crate) fn build_warming_request(
    messages: Arc<Vec<crate::message::Message>>,
    tools: Arc<Vec<crate::provider::ToolSchema>>,
    model: Option<String>,
) -> Request {
    Request {
        messages,
        tools,
        model,
        reasoning_effort: None,
        max_tokens: Some(1),
    }
}

/// 预热任务主体(test 注入短间隔/轮数)。
///
/// `generation` 与 `my_generation` 不一致(新 turn 已开始)即退出;
/// provider 报错也退出(端点异常时续命无意义)。
pub(crate) struct WarmingInputs {
    pub provider: Arc<dyn Provider>,
    pub messages: Arc<Vec<crate::message::Message>>,
    pub tools: Arc<Vec<crate::provider::ToolSchema>>,
    pub model: Option<String>,
    pub generation: Arc<AtomicU64>,
    pub my_generation: u64,
    pub cancel: CancellationToken,
}

#[allow(clippy::too_many_arguments)] // 收拢前的兼容壳;间隔/轮数保留 test 注入
pub(crate) async fn run_warming(inputs: WarmingInputs, interval: Duration, rounds: u32) {
    let WarmingInputs {
        provider,
        messages,
        tools,
        model,
        generation,
        my_generation,
        cancel,
    } = inputs;
    for _ in 0..rounds {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(interval) => {}
        }
        if generation.load(Ordering::Relaxed) != my_generation {
            return;
        }
        let request =
            build_warming_request(Arc::clone(&messages), Arc::clone(&tools), model.clone());
        match provider.complete(request, &cancel).await {
            Ok(resp) => {
                tracing::debug!(
                    prompt_tokens = resp.prompt_tokens,
                    cached_tokens = resp.cached_tokens,
                    "cache warming touch"
                );
            }
            Err(e) => {
                tracing::warn!(error = %e, "cache warming touch failed; stopping warm loop");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Message;
    use crate::provider::{Chunk, CompleteResponse, ToolSchema};
    use async_trait::async_trait;
    use std::sync::atomic::AtomicUsize;

    /// 计数 provider:记录每次请求的 max_tokens,只回 Usage。
    struct CountingProvider {
        calls: AtomicUsize,
        max_tokens_seen: std::sync::Mutex<Vec<Option<u32>>>,
    }

    #[async_trait]
    impl Provider for CountingProvider {
        fn name(&self) -> &str {
            "counting"
        }
        fn model(&self) -> &str {
            "m"
        }
        async fn complete(
            &self,
            request: Request,
            _cancel: &CancellationToken,
        ) -> crate::error::Result<CompleteResponse> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.max_tokens_seen
                .lock()
                .unwrap()
                .push(request.max_tokens);
            Ok(CompleteResponse {
                text: String::new(),
                tool_calls: Vec::new(),
                prompt_tokens: 100,
                completion_tokens: 0,
                cached_tokens: 100,
                output_truncated: false,
            })
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
        {
            unreachable!("warming uses complete")
        }
    }

    fn warm_inputs(
        provider: Arc<CountingProvider>,
        gen: Arc<AtomicU64>,
        my_generation: u64,
    ) -> WarmingInputs {
        WarmingInputs {
            provider,
            messages: msgs(),
            tools: tools(),
            model: None,
            generation: gen,
            my_generation,
            cancel: CancellationToken::new(),
        }
    }

    fn warm_inputs_cancel(
        provider: Arc<CountingProvider>,
        cancel: CancellationToken,
    ) -> WarmingInputs {
        WarmingInputs {
            provider,
            messages: msgs(),
            tools: tools(),
            model: None,
            generation: Arc::new(AtomicU64::new(1)),
            my_generation: 1,
            cancel,
        }
    }

    fn msgs() -> Arc<Vec<Message>> {
        Arc::new(vec![Message::user("hi")])
    }

    fn tools() -> Arc<Vec<ToolSchema>> {
        Arc::new(Vec::new())
    }

    #[tokio::test]
    async fn warms_exact_rounds_with_max_tokens_one() {
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
            max_tokens_seen: std::sync::Mutex::new(Vec::new()),
        });
        let gen = Arc::new(AtomicU64::new(1));
        run_warming(
            warm_inputs(provider.clone(), gen, 1),
            Duration::from_millis(20),
            3,
        )
        .await;
        assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
        assert_eq!(
            *provider.max_tokens_seen.lock().unwrap(),
            vec![Some(1), Some(1), Some(1)]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn new_turn_generation_stops_warming() {
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
            max_tokens_seen: std::sync::Mutex::new(Vec::new()),
        });
        let gen = Arc::new(AtomicU64::new(1));
        // 首轮 sleep 期间 bump 代数 → 一次都不该发。曾用真实时钟等「5ms bump
        // 先于 200ms 首轮触发」，满载门禁下 spawn 任务可能迟迟不被调度，
        // 首轮先触碰（quality:full 实际复现）。start_paused 虚拟时钟下
        // 定时器按到期顺序确定触发，5ms bump 必然先于 200ms 首轮，
        // 竞态根因消除；断言语义不变：代数变更、首次触碰前生效。
        let g = Arc::clone(&gen);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            g.fetch_add(1, Ordering::SeqCst);
        });
        run_warming(
            warm_inputs(provider.clone(), gen, 1),
            Duration::from_millis(200),
            5,
        )
        .await;
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            0,
            "generation bump must abort before first touch"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_stops_warming() {
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
            max_tokens_seen: std::sync::Mutex::new(Vec::new()),
        });
        let cancel = CancellationToken::new();
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            c.cancel();
        });
        // 曾用真实时钟等「5ms 取消先于 200ms 首轮触发」，满载门禁下 OS 定时器
        // 合并 + 调度延迟可让首轮先触碰。start_paused 虚拟时钟下定时器按到期
        // 顺序确定触发，5ms 取消必然先于首轮，竞态根因消除；断言语义不变：
        // 中途取消、首次触碰前生效。
        run_warming(
            warm_inputs_cancel(provider.clone(), cancel),
            Duration::from_millis(200),
            5,
        )
        .await;
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn warming_request_shape() {
        let r = build_warming_request(msgs(), tools(), Some("m".into()));
        assert_eq!(r.max_tokens, Some(1));
        assert!(r.reasoning_effort.is_none());
        assert_eq!(r.model.as_deref(), Some("m"));
    }
}
