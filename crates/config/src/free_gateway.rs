//! 内置免费通道（DT-AI-Free）：网关地址解析 + provider 常驻注入。
//!
//! 参考姊妹项目 dtcloud_work_buddy 的同名机制（2026-09-11 拆分版）移植：
//! 网关是官方维护的 OpenAI 兼容中转，**不校验 Authorization、按设备限额**，
//! 后端接长期免费模型。目标是零配置开箱即用——用户不需要输入任何 api key
//! 就有一个可用通道；配了自有 provider 的用户也保留该通道作为备选。
//!
//! 与 work_buddy 的差异（有意为之）：
//! - 覆盖用的环境变量叫 `DTCODE_FREE_GATEWAY_URL`（work_buddy 是
//!   `WB_FREE_GATEWAY_URL`，两个产品独立联调互不干扰）；
//! - v1 不做启动时 `/v1/models` 拉取与缓存自愈，用静态兜底清单
//!   （网关换模型后手动改 config `free_gateway_url`/`models` 或等后续批次）；
//! - 注入只在 `Config::load()` / `load_or_auto()` 的内存副本上生效，
//!   **绝不落盘**——配置写回一律 `load` → 修改 → save（与 env 回退同约定）。

use crate::types::ProviderEntry;
use std::collections::HashMap;

/// 内置免费通道的 provider 实例名（稳定标识，设置面板/`/model` 按它识别）。
pub const BUILTIN_FREE_PROVIDER_NAME: &str = "DT-AI-Free";

/// 内置免费通道的默认网关地址（OpenAI 兼容）。
///
/// 网关不校验 Authorization；`api_key` 里的占位串仅为通过 provider 层的
/// 非空校验，不代表真实凭据。联调或自建网关时用 `DTCODE_FREE_GATEWAY_URL`
/// 环境变量覆盖。
pub(crate) const DEFAULT_BUILTIN_FREE_BASE_URL: &str = "https://free-gateway.zyfdtsite.com/v1";

/// 兜底模型清单（2026-11-04 以全新设备身份逐模型实测网关真实路由后更新）。
///
/// 网关已引入档位路由（探索者/领航员/架构师/觉醒者/奇点/超智），新设备默认
/// 探索者档；`GLM-4.7-Flash`（仅领航员）与已下线的 `glm-5.3` 对新用户全部
/// 403，零配置开箱即用的契约被打破。清单只收**最低档实测可用**的模型——
/// 探索者档选更高档模型会直接 403，高档用户在 config 自行添加：
/// - `LongCat-2.5-Preview`：全部六档可用，1M ctx（网关目录值），新默认；
/// - `openrouter-free`：探索者/领航员可用。
///
/// 注意 `/v1/models` 是目录快照，与真实路由不符（doubao/ark 系列声明探索者
/// 可用但后端无绑定渠道，实测 503），不得直接照抄目录。
/// 仅静态预置；网关侧换模型后需同步此处（后续批次可接启动拉取自愈）。
pub(crate) const DEFAULT_BUILTIN_FREE_MODEL: &str = "LongCat-2.5-Preview";
pub(crate) const DEFAULT_BUILTIN_FREE_MODELS: [&str; 2] =
    ["LongCat-2.5-Preview", "openrouter-free"];

/// 内置免费通道网关地址解析，三级优先：
/// `DTCODE_FREE_GATEWAY_URL` 环境变量（联调用）> 配置文件 `free_gateway_url`
/// （自建/切换中转站用）> 官方默认常量。
#[must_use]
pub fn free_gateway_base_url(cfg_url: Option<&str>) -> String {
    if let Some(env) = std::env::var("DTCODE_FREE_GATEWAY_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        return env;
    }
    if let Some(url) = cfg_url.map(str::trim).filter(|v| !v.is_empty()) {
        return url.to_string();
    }
    DEFAULT_BUILTIN_FREE_BASE_URL.into()
}

/// 内置免费通道的 provider 预置（占位 key，见模块文档）。
#[must_use]
pub fn builtin_free_provider(gateway_url: Option<&str>) -> ProviderEntry {
    ProviderEntry {
        name: BUILTIN_FREE_PROVIDER_NAME.into(),
        kind: "openai".into(),
        base_url: free_gateway_base_url(gateway_url),
        model: DEFAULT_BUILTIN_FREE_MODEL.into(),
        // 占位串：网关不校验 Authorization，这里只为通过 provider 层的
        // "缺 key 即报错" 校验（与 work_buddy 同一手法）。
        api_key: BUILTIN_FREE_PROVIDER_NAME.into(),
        api_key_env: String::new(),
        models: DEFAULT_BUILTIN_FREE_MODELS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        extra: HashMap::new(),
        model_alias: None,
        // 默认模型 LongCat-2.5-Preview 的网关目录上下文值。
        context_window: Some(1_000_000),
        thinking: None,
        compat: None,
    }
}

/// 内置免费通道注入：常驻追加（配了自有 provider 的用户也保留该通道），
/// 同名条目已存在（如用户在 config.toml 手动配过）则跳过。幂等。
pub fn apply_builtin_free_fallback(providers: &mut Vec<ProviderEntry>, gateway_url: Option<&str>) {
    if !providers
        .iter()
        .any(|p| p.name == BUILTIN_FREE_PROVIDER_NAME)
    {
        providers.push(builtin_free_provider(gateway_url));
    }
}

/// 是否为内置免费通道（按实例名判定）。
#[must_use]
pub fn is_builtin_free(p: &ProviderEntry) -> bool {
    p.name == BUILTIN_FREE_PROVIDER_NAME
}

/// 用户显式切换到免费通道时的**可落盘**形态：与注入条目同字段，但清空
/// extra——设备身份（device_id/device_name）由 provider 装配时动态注入，
/// 落盘无意义且会随设备迁移失效。下次加载时同名条目存在，注入自动跳过。
#[must_use]
pub fn free_channel_persisted_entry(gateway_url: Option<&str>) -> ProviderEntry {
    let mut entry = builtin_free_provider(gateway_url);
    entry.extra.clear();
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    /// env 测试串行化锁：`DTCODE_FREE_GATEWAY_URL` 是进程级 env，并行测试
    /// 会互相覆盖（与 loader.rs 的 serial 测试同一理由）。
    #[serial_test::serial]
    #[test]
    fn url_resolution_env_beats_config_beats_default() {
        let prev = std::env::var("DTCODE_FREE_GATEWAY_URL").ok();
        std::env::set_var("DTCODE_FREE_GATEWAY_URL", "https://env.example/v1");
        assert_eq!(
            free_gateway_base_url(Some("https://cfg.example/v1")),
            "https://env.example/v1"
        );
        std::env::remove_var("DTCODE_FREE_GATEWAY_URL");
        assert_eq!(
            free_gateway_base_url(Some("https://cfg.example/v1")),
            "https://cfg.example/v1"
        );
        // 空串配置视同未配置，回落默认常量。
        assert_eq!(
            free_gateway_base_url(Some("  ")),
            DEFAULT_BUILTIN_FREE_BASE_URL
        );
        assert_eq!(free_gateway_base_url(None), DEFAULT_BUILTIN_FREE_BASE_URL);
        match prev {
            Some(v) => std::env::set_var("DTCODE_FREE_GATEWAY_URL", v),
            None => std::env::remove_var("DTCODE_FREE_GATEWAY_URL"),
        }
    }

    // 以下两个用例经 builtin_free_provider → free_gateway_base_url 读取
    // DTCODE_FREE_GATEWAY_URL；与上方 env 优先级用例同为 serial——否则并行
    // 调度撞进 env 设置窗口会误判（quality:quick 曾实爆"手配地址须保留"）。
    #[serial_test::serial]
    #[test]
    fn injected_entry_shape_matches_gateway_contract() {
        let p = builtin_free_provider(None);
        assert_eq!(p.name, BUILTIN_FREE_PROVIDER_NAME);
        assert_eq!(p.kind, "openai");
        assert_eq!(p.model, DEFAULT_BUILTIN_FREE_MODEL);
        assert_eq!(
            p.models,
            vec!["LongCat-2.5-Preview", "openrouter-free"],
            "兜底清单必须是探索者档（新设备默认）实测可用模型"
        );
        // 占位 key 非空（provider 层校验要求），且指向默认网关。
        assert!(!p.api_key.is_empty());
        assert_eq!(p.base_url, DEFAULT_BUILTIN_FREE_BASE_URL);
        assert_eq!(p.context_window, Some(1_000_000));
    }

    #[serial_test::serial]
    #[test]
    fn injection_is_idempotent_and_respects_manual_config() {
        let mut providers = vec![builtin_free_provider(Some("https://custom.example/v1"))];
        apply_builtin_free_fallback(&mut providers, None);
        assert_eq!(providers.len(), 1, "同名手配条目不得重复注入");
        assert_eq!(
            providers[0].base_url, "https://custom.example/v1",
            "用户手配的网关地址必须保留"
        );

        let mut empty: Vec<ProviderEntry> = Vec::new();
        apply_builtin_free_fallback(&mut empty, None);
        apply_builtin_free_fallback(&mut empty, None);
        assert_eq!(empty.len(), 1, "重复注入必须被去重");
        assert!(is_builtin_free(&empty[0]));
    }
}
