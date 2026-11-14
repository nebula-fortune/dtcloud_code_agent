//! OpenTelemetry metrics 遥测（`[telemetry]` 段，默认关）。
//!
//! 对标 Gemini CLI 的 OTel metrics 面 / Claude Code 的 OTEL 导出：token 用量
//! （按 provider/model）、工具调用计数与耗时、turn 计数与时延。双出口：
//! - OTLP http-proto（`otlp_endpoint` 非空时）——reqwest blocking client +
//!   rustls（workspace 无 tonic；SDK 后台线程导出不配 async client，见
//!   opentelemetry-otlp 文档警告）。
//! - 本地 JSONL 审计流（`jsonl` 开关，`~/.dtcloud-code/telemetry.jsonl`，
//!   0o600）——schema_metrics 范式。
//!
//! 铁律：**遥测不得影响主流程**。任何初始化/导出失败静默降级为 no-op；
//! 未启用时所有埋点函数是零成本空操作（OnceLock 未初始化 → 直接返回）。

use dtcloud_code_config::TelemetryConfig;
use opentelemetry::metrics::{Counter, Histogram, Meter, MeterProvider};
use opentelemetry::KeyValue;
use opentelemetry_otlp::WithExportConfig;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::resource::Resource;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// 进程级遥测状态（`init` 后经 [`TELEMETRY`] 全局可达；未启用时不初始化，
/// 所有 `record_*` 为 no-op）。
struct Telemetry {
    /// OTLP 导出器持有者（flush 用）；None = 未配 OTLP。
    provider: Option<SdkMeterProvider>,
    jsonl: Option<TelemetryJsonl>,
    instruments: Instruments,
}

static TELEMETRY: std::sync::OnceLock<Telemetry> = std::sync::OnceLock::new();

/// 一次性装配的 metric instruments（同一 meter 下建一次）。
struct Instruments {
    token_usage: Counter<u64>,
    tool_calls: Counter<u64>,
    tool_duration: Histogram<f64>,
    turn_duration: Histogram<f64>,
    turns: Counter<u64>,
}

impl Instruments {
    fn build(meter: &Meter) -> Self {
        Self {
            token_usage: meter
                .u64_counter("dtcode.token.usage")
                .with_description("LLM token usage by provider/model/kind")
                .build(),
            tool_calls: meter
                .u64_counter("dtcode.tool.calls")
                .with_description("Tool invocation count by tool/outcome")
                .build(),
            tool_duration: meter
                .f64_histogram("dtcode.tool.duration")
                .with_unit("ms")
                .with_description("Tool execution duration in milliseconds")
                .build(),
            turn_duration: meter
                .f64_histogram("dtcode.turn.duration")
                .with_unit("ms")
                .with_description("Agent turn duration in milliseconds")
                .build(),
            turns: meter
                .u64_counter("dtcode.turn.count")
                .with_description("Agent turns by outcome")
                .build(),
        }
    }
}

/// 进程级初始化：启用才建导出器/JSONL；任何失败静默降级。幂等（OnceLock）。
pub fn init(config: &TelemetryConfig) {
    if !config.enabled {
        return;
    }
    let provider = build_otlp_provider(config);
    let jsonl = TelemetryJsonl::open_default_path().filter(|_| config.jsonl);
    let _ = TELEMETRY.set(Telemetry {
        instruments: Instruments::build(&meter_for(&provider)),
        provider,
        jsonl,
    });
}

/// meter：有 provider 用真 meter，否则 noop（调用点零分支）。
fn meter_for(provider: &Option<SdkMeterProvider>) -> Meter {
    match provider {
        Some(p) => p.meter("dtcloud-code"),
        None => opentelemetry::global::meter("dtcloud-code"),
    }
}

/// OTLP http-proto 导出器（endpoint 非空才建；失败静默 None）。
fn build_otlp_provider(config: &TelemetryConfig) -> Option<SdkMeterProvider> {
    let endpoint = config.otlp_endpoint.trim();
    if endpoint.is_empty() {
        return None;
    }
    let exporter = opentelemetry_otlp::MetricExporter::builder()
        .with_http()
        // OTLP/protobuf 编码由 crate 的 http-proto feature 决定（0.33 起
        // 编码随 feature 走，builder 不再单独选 protocol）。
        .with_endpoint(endpoint)
        .with_timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let interval = config.export_interval_secs.max(1);
    let reader = PeriodicReader::builder(exporter)
        .with_interval(Duration::from_secs(interval))
        .build();
    let resource = Resource::builder()
        .with_service_name("dtcloud-code")
        .with_attribute(KeyValue::new("service.version", env!("CARGO_PKG_VERSION")))
        .build();
    Some(
        SdkMeterProvider::builder()
            .with_reader(reader)
            .with_resource(resource)
            .build(),
    )
}

pub(crate) fn record_token_usage(
    provider: &str,
    model: &str,
    prompt_tokens: u32,
    completion_tokens: u32,
    cached_tokens: u32,
) {
    let Some(state) = TELEMETRY.get() else { return };
    let provider_kv = KeyValue::new("provider", provider.to_string());
    let model_kv = KeyValue::new("model", model.to_string());
    for (kind, value) in [
        ("prompt", u64::from(prompt_tokens)),
        ("completion", u64::from(completion_tokens)),
        ("cached", u64::from(cached_tokens)),
    ] {
        state.instruments.token_usage.add(
            value,
            &[
                provider_kv.clone(),
                model_kv.clone(),
                KeyValue::new("kind", kind),
            ],
        );
    }
    if let Some(jsonl) = &state.jsonl {
        jsonl.record_token_usage(
            provider,
            model,
            prompt_tokens,
            completion_tokens,
            cached_tokens,
        );
    }
}

pub(crate) fn record_tool_call(tool: &str, outcome: &str) {
    let Some(state) = TELEMETRY.get() else { return };
    state.instruments.tool_calls.add(
        1,
        &[
            KeyValue::new("tool", tool.to_string()),
            KeyValue::new("outcome", outcome.to_string()),
        ],
    );
    if let Some(jsonl) = &state.jsonl {
        jsonl.record_tool_call(tool, outcome);
    }
}

/// 工具执行耗时（execute_tool 内测得；与计数分离——finalize 统一落点
/// 拿不到时长，execute_tool 是串行/并行两条路径的共同执行现场）。
pub(crate) fn record_tool_duration(tool: &str, duration_ms: u64) {
    let Some(state) = TELEMETRY.get() else { return };
    state.instruments.tool_duration.record(
        f64::from(u32::try_from(duration_ms).unwrap_or(u32::MAX)),
        &[KeyValue::new("tool", tool.to_string())],
    );
    if let Some(jsonl) = &state.jsonl {
        jsonl.record_tool_duration(tool, duration_ms);
    }
}

pub(crate) fn record_turn(outcome: &str, duration_ms: u64, rounds: u32, tool_calls: u32) {
    let Some(state) = TELEMETRY.get() else { return };
    let attrs = [KeyValue::new("outcome", outcome.to_string())];
    state.instruments.turns.add(1, &attrs);
    state.instruments.turn_duration.record(
        f64::from(u32::try_from(duration_ms).unwrap_or(u32::MAX)),
        &attrs,
    );
    if let Some(jsonl) = &state.jsonl {
        jsonl.record_turn(outcome, duration_ms, rounds, tool_calls);
    }
}

/// 强制刷新（OTLP 立即导出一轮 + JSONL 已逐条即刷）。退出屏障调用；
/// 未初始化时 no-op。失败静默（遥测不影响退出路径）。
pub fn flush() {
    if let Some(state) = TELEMETRY.get() {
        if let Some(provider) = &state.provider {
            let _ = provider.force_flush();
        }
    }
}

/// JSONL 默认路径：`<data_dir>/telemetry.jsonl`（util::dtcloud_data_dir，
/// 与 schema_usage.jsonl 同目录）。目录不可解析时 None（测试隔离）。
pub fn telemetry_jsonl_default_path() -> Option<PathBuf> {
    crate::util::dtcloud_data_dir().map(|dir| dir.join("telemetry.jsonl"))
}

/// Append-only JSONL 写入器（schema_metrics 范式：写入失败静默丢弃）。
struct TelemetryJsonl {
    writer: Mutex<Option<BufWriter<File>>>,
}

impl TelemetryJsonl {
    /// 打开（或创建）默认路径文件；不可写路径时 writer 为 None，record 恒 no-op。
    fn open_default_path() -> Option<Self> {
        let path = telemetry_jsonl_default_path()?;
        Some(Self::open_path(path))
    }

    fn open_path(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        #[cfg(unix)]
        let file = {
            use std::os::unix::fs::OpenOptionsExt;
            OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&path)
                .ok()
        };
        #[cfg(not(unix))]
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Self {
            writer: Mutex::new(file.map(BufWriter::new)),
        }
    }

    fn write_event(&self, event: impl serde::Serialize) {
        let line = match serde_json::to_string(&event) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut guard = match self.writer.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(w) = guard.as_mut() {
            let _ = writeln!(w, "{line}");
            // 每条即刷：turn 级低频写路径，换取崩溃/测试下不丢行。
            let _ = w.flush();
        }
    }

    fn record_token_usage(
        &self,
        provider: &str,
        model: &str,
        prompt: u32,
        completion: u32,
        cached: u32,
    ) {
        self.write_event(TokenUsageEvent {
            kind: KIND_TOKEN_USAGE,
            ts: chrono::Utc::now(),
            provider: provider.to_string(),
            model: model.to_string(),
            prompt,
            completion,
            cached,
        });
    }

    fn record_tool_call(&self, tool: &str, outcome: &str) {
        self.write_event(ToolCallEvent {
            kind: KIND_TOOL_CALL,
            ts: chrono::Utc::now(),
            tool: tool.to_string(),
            outcome: outcome.to_string(),
        });
    }

    fn record_tool_duration(&self, tool: &str, duration_ms: u64) {
        self.write_event(ToolDurationEvent {
            kind: KIND_TOOL_DURATION,
            ts: chrono::Utc::now(),
            tool: tool.to_string(),
            duration_ms,
        });
    }

    fn record_turn(&self, outcome: &str, duration_ms: u64, rounds: u32, tool_calls: u32) {
        self.write_event(TurnEvent {
            kind: KIND_TURN,
            ts: chrono::Utc::now(),
            outcome: outcome.to_string(),
            duration_ms,
            rounds,
            tool_calls,
        });
    }
}

#[derive(serde::Serialize)]
struct TokenUsageEvent {
    kind: &'static str,
    ts: chrono::DateTime<chrono::Utc>,
    provider: String,
    model: String,
    prompt: u32,
    completion: u32,
    cached: u32,
}

#[derive(serde::Serialize)]
struct ToolCallEvent {
    kind: &'static str,
    ts: chrono::DateTime<chrono::Utc>,
    tool: String,
    outcome: String,
}

#[derive(serde::Serialize)]
struct ToolDurationEvent {
    kind: &'static str,
    ts: chrono::DateTime<chrono::Utc>,
    tool: String,
    duration_ms: u64,
}

#[derive(serde::Serialize)]
struct TurnEvent {
    kind: &'static str,
    ts: chrono::DateTime<chrono::Utc>,
    outcome: String,
    duration_ms: u64,
    rounds: u32,
    tool_calls: u32,
}

const KIND_TOKEN_USAGE: &str = "token_usage";
const KIND_TOOL_CALL: &str = "tool_call";
const KIND_TOOL_DURATION: &str = "tool_duration";
const KIND_TURN: &str = "turn";

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试专用装配：显式 JSONL 路径（绕过 default_path 的 HOME 解析）。
    /// 写进程级 OnceLock——与其他遥测测试互斥（serial_test 队列）。
    fn init_for_tests(jsonl_path: Option<PathBuf>) -> bool {
        let meter = opentelemetry::global::meter("dtcloud-code");
        TELEMETRY
            .set(Telemetry {
                instruments: Instruments::build(&meter),
                provider: None,
                jsonl: jsonl_path.map(TelemetryJsonl::open_path),
            })
            .is_ok()
    }

    #[serial_test::serial]
    #[test]
    fn records_flow_to_jsonl() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let jsonl_path = dir.path().join("telemetry.jsonl");

        assert!(init_for_tests(Some(jsonl_path.clone())));

        record_token_usage("mock", "mock-model", 10, 5, 2);
        record_tool_call("bash", "success");
        record_tool_call("read_file", "rejected");
        record_tool_duration("bash", 42);
        record_turn("success", 1_000, 3, 2);
        flush();

        // JSONL：5 行、kind 可辨、负载字段齐全（OTel 数据面由下方 wiremock
        // 烟测覆盖——0.33 的 SDK testing 模块已无 InMemoryMetricExporter）。
        let content = std::fs::read_to_string(&jsonl_path).expect("read jsonl");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 5, "five records: {content}");
        assert!(content.contains("\"kind\":\"token_usage\""));
        assert!(content.contains("\"kind\":\"tool_call\""));
        assert!(content.contains("\"kind\":\"tool_duration\""));
        assert!(content.contains("\"kind\":\"turn\""));
        assert!(content.contains("\"provider\":\"mock\""));
        assert!(content.contains("\"outcome\":\"rejected\""));
    }

    #[serial_test::serial]
    #[test]
    fn records_are_noop_before_init() {
        // 若此前没有 serial 测试初始化全局，这是纯 no-op；若已初始化，
        // 也不应 panic——两种状态下调用安全性都是契约的一部分。
        record_token_usage("p", "m", 1, 1, 1);
        record_tool_call("t", "success");
        record_turn("success", 1, 1, 1);
        flush();
    }

    /// OTLP http-proto 烟测：blocking exporter 对 wiremock collector 发
    /// protobuf POST；proto 编码里指标名以明文出现，可对 body 做包含断言
    /// （不经全局 TELEMETRY，无 serial 需求）。
    #[tokio::test]
    async fn otlp_export_posts_protobuf_to_endpoint() {
        type CapturedHits = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;
        let server = wiremock::MockServer::start().await;
        let hits: CapturedHits = Default::default();
        let hits_for_mock = hits.clone();
        let mock = wiremock::Mock::given(wiremock::matchers::method("POST")).respond_with(
            move |req: &wiremock::Request| {
                let content_type = req
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                hits_for_mock
                    .lock()
                    .unwrap()
                    .push((content_type, req.body.clone()));
                wiremock::ResponseTemplate::new(200)
            },
        );
        mock.mount(&server).await;

        let exporter = opentelemetry_otlp::MetricExporter::builder()
            .with_http()
            .with_endpoint(server.uri())
            .with_timeout(Duration::from_secs(5))
            .build()
            .expect("exporter builds");
        let reader = PeriodicReader::builder(exporter)
            .with_interval(Duration::from_secs(60))
            .build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();

        let meter = provider.meter("dtcloud-code");
        meter.u64_counter("dtcode.otlp.smoke").build().add(1, &[]);
        provider.force_flush().expect("force flush exports");

        // force_flush 同步触发导出；容忍极小调度延迟做 deadline 轮询。
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while hits.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let captured = hits.lock().unwrap();
        assert!(!captured.is_empty(), "no OTLP POST reached the collector");
        for (content_type, body) in captured.iter() {
            assert!(
                content_type.starts_with("application/x-protobuf"),
                "unexpected content-type: {content_type}"
            );
            assert!(!body.is_empty());
        }
        let lossy = String::from_utf8_lossy(&captured[0].1);
        assert!(
            lossy.contains("dtcode.otlp.smoke"),
            "metric name missing in protobuf body"
        );
    }
}
