//! DT-AI-Free 网关模型探测：按设备档位实测可用模型，驱动 `/model` 切换清单。
//!
//! 背景（2026-11 网关档位路由改造）：网关按设备等级路由（探索者/领航员/
//! 架构师/觉醒者/奇点/超智），静态兜底清单只含探索者档可用模型——高档设备
//! 想用 `deepseek-v4-pro` 等必须手改 config。而 `/v1/models` 是目录快照、
//! 与真实路由不符（`glm-5.2` 列了但 403、doubao/ark 系列声明可用但上游无
//! 绑定渠道 503），照抄目录会给出选了就 403 的清单。**真实可用性只能以
//! 最小补全请求实测。**
//!
//! 设计（见 docs/plans/batch7_rfc_daemon_automations.md 后续批次账）：
//! - 仅 serve/daemon 装配路径探测（[`crate::commands::serve`] 的
//!   `assemble_serve_state`，两宿主共用单点）；一次性 CLI 路径不探测，避免
//!   冷启动延迟，沿用静态兜底清单。
//! - 候选集是跨档位的已知模型名（[`PROBE_CANDIDATES`]），并发发出
//!   `max_tokens=1` 的最小补全请求，按 HTTP 状态三态分类
//!   （200=可用 / 403、503=档位或渠道拒绝 / 其余=未知）。
//! - 结果落 `gateway_models_cache.json`（数据目录，24h TTL，按 base_url
//!   分桶）：TTL 内的后续装配零网络开销。
//! - 合并规则（[`merged_models`]）：注入通道默认模型恒居首（探活失败也不
//!   摘除——探测有误比清单少一项更伤）；静态清单里被拒绝的摘除、未知保留；
//!   实测通过的候选拼尾。探测整体失败（网络不可达）时静态清单原样保留。
//! - 所有错误静默降级（debug 日志），探测是增强不是依赖。

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use dtcloud_code_config::ProviderEntry;
use serde::{Deserialize, Serialize};

use crate::util::paths::dtcloud_data_dir;

/// 跨档位探测候选（2026-11-04 逐模型实测时的已知名单；探索者档两模型已在
/// 静态清单里，不重复探测）。上限刻意收敛——免费网关按设备限额，探测是
/// 一次性小请求但也不可挥霍。
pub const PROBE_CANDIDATES: &[&str] = &[
    "deepseek-v4-pro",
    "deepseek-flash",
    "MiniMax-M3",
    "MiniMax-M2.7-highspeed",
    "glm-4.7-flashx",
    "glm-5.2",
    "gpt-5.6",
    "glm-5.3-flashx",
];

/// 缓存新鲜度上限：档位调整是低频事件，24h 重探一次足够。
const CACHE_TTL_SECS: u64 = 24 * 3600;
/// 单候选补全请求超时；并发探测整体耗时上界 ≈ 单请求超时。
const PROBE_TIMEOUT_SECS: u64 = 8;
/// refresh 全程上界（含缓存 IO 与并发探测），超过则放弃本次更新并保留
/// 现有清单——装配路径不允许被探测拖死。
pub const REFRESH_BUDGET_SECS: u64 = 20;

/// 单模型探活结论。`Unknown` 意味着"探测本身不可信"（网络/网关异常），
/// 合并时不得据此摘除任何模型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeVerdict {
    /// 200：网关接受了该模型的最小补全请求。
    Verified,
    /// 403（档位不含）或 503（渠道未绑定）：设备当前确实用不了。
    Denied,
    /// 网络错误、5xx 网关自身故障、其余状态码——结论不可信。
    Unknown,
}

/// 一次探测的完整报告（缓存载体 + 合并输入）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ProbeReport {
    /// 缓存格式版本（结构演进时拒绝旧档）。
    version: u32,
    /// 探测时的 Unix 秒。
    pub probed_at: u64,
    /// 按哪个网关探测的——切换网关（自建/环境变量覆盖）后缓存作废。
    pub base_url: String,
    /// 实测可用的候选（不含静态清单，调用方自行合并）。
    pub verified: Vec<String>,
    /// 实测被拒绝的候选（含静态清单中被拒项，合并时摘除用）。
    pub denied: Vec<String>,
}

const CACHE_VERSION: u32 = 1;
const CACHE_FILE: &str = "gateway_models_cache.json";

/// 对 `candidates` 逐个跑 `checker`（并发），汇总三态结论。
/// `checker` 泛型注入：生产实现走 HTTP，测试传桩。参数用所有权 `String`——
/// HRTB 下 `Fn(&str) -> F` 的 F 不允许借用 `&str`，所有权化让 F 只捕获
/// 闭包环境的固定生命周期，类型可单化。
pub async fn probe_candidates<C, F>(candidates: &[&str], checker: C) -> (Vec<String>, Vec<String>)
where
    C: Fn(String) -> F,
    F: std::future::Future<Output = ProbeVerdict>,
{
    let checks = futures::future::join_all(candidates.iter().map(|m| {
        let f = checker((*m).to_string());
        async move { ((*m).to_string(), f.await) }
    }))
    .await;
    let mut verified = Vec::new();
    let mut denied = Vec::new();
    for (model, verdict) in checks {
        match verdict {
            ProbeVerdict::Verified => verified.push(model.to_string()),
            ProbeVerdict::Denied => denied.push(model.to_string()),
            ProbeVerdict::Unknown => {}
        }
    }
    (verified, denied)
}

/// 合并规则：默认模型恒居首；静态清单摘除被拒项、保留未知项；实测通过的
/// 候选拼尾（去重、保持候选顺序）。
pub fn merged_models(
    default_model: &str,
    static_list: &[String],
    verified: &[String],
    denied: &[String],
) -> Vec<String> {
    let mut out = vec![default_model.to_string()];
    let denied: HashSet<_> = denied.iter().collect();
    for m in static_list {
        if m != default_model && !denied.contains(m) && !out.contains(m) {
            out.push(m.clone());
        }
    }
    for m in verified {
        if m != default_model && !out.contains(m) {
            out.push(m.clone());
        }
    }
    out
}

/// 读取缓存；TTL 过期、版本不符或 base_url 不一致时返回 None。
/// 调用点在异步装配路径，IO 走 tokio::fs（不阻塞 worker）。
async fn load_cache(base_url: &str, now: u64) -> Option<ProbeReport> {
    let dir = dtcloud_data_dir()?;
    let path = dir.join(CACHE_FILE);
    let map: std::collections::HashMap<String, ProbeReport> =
        serde_json::from_str(&tokio::fs::read_to_string(path).await.ok()?).ok()?;
    let report = map.get(base_url)?;
    if report.version != CACHE_VERSION {
        return None;
    }
    (now <= report.probed_at.saturating_add(CACHE_TTL_SECS)).then(|| report.clone())
}

/// 写缓存（按 base_url 分桶保留其他网关的记录）。
async fn save_cache(report: ProbeReport) -> Option<()> {
    let dir = dtcloud_data_dir()?;
    let path = dir.join(CACHE_FILE);
    // 读旧档 → 覆盖本 base_url 桶 → 原子写（临时文件 + rename）。
    let mut map: std::collections::HashMap<String, ProbeReport> = tokio::fs::read_to_string(&path)
        .await
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    map.insert(report.base_url.clone(), report.clone());
    let json = serde_json::to_string(&map).ok()?;
    let tmp = path.with_extension("json.tmp");
    tokio::fs::write(&tmp, json).await.ok()?;
    tokio::fs::rename(&tmp, &path).await.ok()?;
    Some(())
}

/// 单候选的 HTTP 探活：`max_tokens=1` 的最小补全请求。生产实现。
async fn verify_via_http(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    device_id: Option<&str>,
    device_name: Option<&str>,
    model: &str,
) -> ProbeVerdict {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "user", "content": "hi"}],
        "max_tokens": 1,
    });
    let mut req = client
        .post(&url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(PROBE_TIMEOUT_SECS));
    if let Some(id) = device_id {
        req = req.header("x-device-id", id);
    }
    if let Some(name) = device_name {
        req = req.header("x-device-name", name);
    }
    match req.json(&body).send().await {
        Ok(resp) => match resp.status().as_u16() {
            200 => ProbeVerdict::Verified,
            403 | 503 => ProbeVerdict::Denied,
            _ => ProbeVerdict::Unknown,
        },
        // 网关 5xx 会在 send 阶段正常返回状态码（reqwest 默认不判状态），
        // 走不到这里；这里是连接级失败——网络不可达，探活不可信。
        Err(_) => ProbeVerdict::Unknown,
    }
}

/// 装配路径入口：若 `entry` 是内置免费通道，用缓存/实测刷新其 `models`。
/// 任何失败静默保留原清单；整体受 [`REFRESH_BUDGET_SECS`] 预算约束。
pub async fn refresh_entry_models(entry: &mut ProviderEntry) {
    if !dtcloud_code_config::is_builtin_free(entry) {
        return;
    }
    let base_url = entry.base_url.clone();
    let api_key = entry.api_key.clone();
    let device_id = dtcloud_code_config::device_id();
    let device_name = {
        let name = dtcloud_code_config::effective_device_name();
        (!name.is_empty()).then_some(name)
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // 1. 缓存新鲜 → 直接用，零网络。
    if let Some(cache) = load_cache(&base_url, now).await {
        entry.models = merged_models(&entry.model, &entry.models, &cache.verified, &cache.denied);
        return;
    }

    // 2. 实测（并发 + 整体预算），成功则写缓存。
    let refreshed = tokio::time::timeout(
        std::time::Duration::from_secs(REFRESH_BUDGET_SECS),
        probe_via_http(
            &base_url,
            &api_key,
            device_id.as_deref(),
            device_name.as_deref(),
        ),
    )
    .await;
    let Some((verified, denied)) = refreshed.ok() else {
        tracing::debug!("gateway probe: budget exceeded, keeping static models");
        return;
    };
    entry.models = merged_models(&entry.model, &entry.models, &verified, &denied);
    let report = ProbeReport {
        version: CACHE_VERSION,
        probed_at: now,
        base_url,
        verified,
        denied,
    };
    if save_cache(report).await.is_none() {
        tracing::debug!("gateway probe: cache write skipped (no data dir)");
    }
}

/// HTTP 探测实现：对 [`PROBE_CANDIDATES`] 并发探活。
async fn probe_via_http(
    base_url: &str,
    api_key: &str,
    device_id: Option<&str>,
    device_name: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    let client = match reqwest::Client::builder().build() {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("gateway probe: client build failed: {e}");
            return (Vec::new(), Vec::new());
        }
    };
    // async move 按引用捕获 client（Fn 闭包复用 8 次，不能 move Client 本体）。
    let client = &client;
    probe_candidates(PROBE_CANDIDATES, |model: String| async move {
        verify_via_http(client, base_url, api_key, device_id, device_name, &model).await
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_list() -> Vec<String> {
        vec!["LongCat-2.5-Preview".into(), "openrouter-free".into()]
    }

    #[test]
    fn merged_keeps_default_first_even_if_denied() {
        // 默认模型被拒也不摘除；静态清单中的未知项（未探测）保留。
        let out = merged_models(
            "LongCat-2.5-Preview",
            &static_list(),
            &[],
            &["LongCat-2.5-Preview".to_string()],
        );
        assert_eq!(out, vec!["LongCat-2.5-Preview", "openrouter-free"]);
    }

    #[test]
    fn merged_drops_denied_keeps_unknown_appends_verified() {
        // openrouter-free 被拒 → 摘除；实测通过的候选拼尾。
        let out = merged_models(
            "LongCat-2.5-Preview",
            &static_list(),
            &["deepseek-v4-pro".into(), "MiniMax-M3".into()],
            &["openrouter-free".into()],
        );
        assert_eq!(
            out,
            vec!["LongCat-2.5-Preview", "deepseek-v4-pro", "MiniMax-M3"][..]
        );
    }

    #[test]
    fn merged_on_total_probe_failure_keeps_static_list() {
        // 全网不可达：verified/denied 全空 → 静态清单原样。
        let out = merged_models("LongCat-2.5-Preview", &static_list(), &[], &[]);
        assert_eq!(out, vec!["LongCat-2.5-Preview", "openrouter-free"]);
    }

    #[tokio::test]
    async fn probe_candidates_classifies_by_verdict() {
        let verdicts: std::collections::HashMap<&str, ProbeVerdict> = [
            ("a", ProbeVerdict::Verified),
            ("b", ProbeVerdict::Denied),
            ("c", ProbeVerdict::Unknown),
        ]
        .into_iter()
        .collect();
        let (verified, denied) = probe_candidates(&["a", "b", "c", "d"], |m: String| {
            let v = verdicts
                .get(m.as_str())
                .copied()
                .unwrap_or(ProbeVerdict::Unknown);
            async move { v }
        })
        .await;
        assert_eq!(verified, ["a"]);
        assert_eq!(denied, ["b"]);
    }

    // HOME 环境变量是进程级的：dtcloud_data_dir 跟随 HOME，与其它读 HOME 的
    // 测试并行会互踩，进 serial 队列（serial_test 只串行化标注用例，但本文件
    // 内其余用例不读 HOME，安全）。
    #[tokio::test]
    #[serial_test::serial]
    async fn cache_roundtrip_and_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let base = "https://gw.example/v1";
        let report = ProbeReport {
            version: CACHE_VERSION,
            probed_at: 1_000,
            base_url: base.into(),
            verified: vec!["deepseek-v4-pro".into()],
            denied: vec!["glm-5.2".into()],
        };
        // save_cache 用 dtcloud_data_dir()（跟随 $HOME），测试里以临时 HOME 隔离。
        let home = dir.path().join("home");
        std::fs::create_dir_all(home.join(".dtcloud-code")).unwrap();
        let prev = std::env::var("HOME").ok();
        std::env::set_var("HOME", &home);

        save_cache(report.clone()).await;
        let hit = load_cache(base, 1_000 + CACHE_TTL_SECS - 1).await;
        assert_eq!(hit, Some(report.clone()), "TTL 内命中");
        let expired = load_cache(base, 1_000 + CACHE_TTL_SECS + 1).await;
        assert_eq!(expired, None, "TTL 过期作废");
        let other = load_cache("https://other.example/v1", 1_000).await;
        assert_eq!(other, None, "不同网关不复用缓存");

        match prev {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
    }
}
