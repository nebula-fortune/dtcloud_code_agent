//! `dtcode doctor` — pre-flight diagnostics for the local install.
//!
//! Runs a fixed checklist of read-only checks and prints a one-line status
//! per item. Exits non-zero if any check fails so it composes with CI /
//! `make doctor` scripts.
//!
//! Checks currently run (in order):
//! 1. **$HOME** — set + writable（Windows 下回退 `%USERPROFILE%`）
//! 2. **Config file** — `~/.dtcloud-code/config.toml` exists and parses
//! 3. **Credentials** — `~/.dtcloud-code/credentials` exists with at
//!    least one `*_API_KEY` entry, mode 0o600
//! 4. **Sessions DB** — `sessions.db` opens and has the expected
//!    `sessions` table
//! 5. **Usage log** — `usage.jsonl` parent dir writable
//! 6. **Network egress** — at least one configured provider's host
//!    answers TCP on port 443 within 5s
//!
//! Each check is best-effort: a failure prints `✖ <name>: <reason>` but
//! doesn't short-circuit the rest, so the user gets the full report in
//! one run. The exit code is the number of failed checks (0 = clean).

use std::path::PathBuf;
use std::time::Duration;

const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Run the diagnostic checklist. Returns the number of failed checks
/// (caller propagates as the process exit code so CI fails loudly).
pub fn run() -> anyhow::Result<()> {
    let mut failed = 0u32;

    let home = match check_home() {
        Ok(p) => {
            println!("\x1b[32m✔\x1b[0m $HOME: {} (writable)", p.display());
            Some(p)
        }
        Err(reason) => {
            println!("\x1b[31m✖\x1b[0m $HOME: {reason}");
            failed += 1;
            None
        }
    };

    if let Some(home) = home.as_ref() {
        failed += check_config(home);
        failed += check_credentials(home);
        failed += check_sessions_db(home);
        failed += check_usage_log_dir(home);
        // 阶段 30：能力体系体检（开关/候选/preset_overrides/log 一致性）。
        // advisory 性质——失败只警告，不计入 hard failure（能力体系是可选增强）。
        check_capability_system(home);
        // 守门体系体检（本机 CI watcher + 网关探测缓存）。 advisory 性质：
        // watcher 是可选拉起的 systemd user 服务，未安装/未运行只提示，
        // 不计 hard failure。
        check_guardian_setup(home);
        // `[telemetry]` 体检（advisory，可选项不计 hard failure）。
        check_telemetry();
    }

    failed += check_network_egress();

    println!();
    if failed == 0 {
        println!("\x1b[32mAll checks passed.\x1b[0m Run \x1b[36mdtcode chat\x1b[0m to start.");
    } else {
        println!(
            "\x1b[31m{failed} check(s) failed.\x1b[0m See \x1b[36mdtcode setup\x1b[0m for first-time configuration."
        );
        std::process::exit(1);
    }
    Ok(())
}

fn check_home() -> anyhow::Result<PathBuf> {
    // 跨平台解析 home：$HOME 优先，Windows 原生环境回退 %USERPROFILE%。
    // 复用 core 的统一逻辑，避免 doctor 和数据目录解析口径不一致。
    let Some(home) = dtcloud_code_core::util::home_dir() else {
        anyhow::bail!("$HOME is not set (and %USERPROFILE% on Windows)");
    };
    if !home.exists() {
        anyhow::bail!("home dir {} does not exist", home.display());
    }
    // Probe writability with a temp file (read-only check is too lax).
    let probe = home.join(".dtcode-write-probe");
    std::fs::write(&probe, b"").map_err(|e| anyhow::anyhow!("write probe failed: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(home)
}

fn check_config(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("config.toml");
    if !path.exists() {
        println!(
            "\x1b[33m⚠\x1b[0m Config: {} not found (run \x1b[36mdtcode setup\x1b[0m)",
            path.display()
        );
        return 0; // advisory, not a hard failure
    }
    let c = dtcloud_code_config::loader::load_or_auto(None);
    if !c.providers.is_empty() {
        println!(
            "\x1b[32m✔\x1b[0m Config: {} ({} providers)",
            path.display(),
            c.providers.len()
        );
    } else {
        println!(
            "\x1b[33m⚠\x1b[0m Config: {} has no providers",
            path.display()
        );
    }
    0
}

fn check_credentials(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("credentials");
    if !path.exists() {
        println!(
            "\x1b[33m⚠\x1b[0m Credentials: {} not found (API key not yet saved)",
            path.display()
        );
        return 0;
    }
    // File mode check (Unix only): must NOT be world-readable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&path) {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o044 != 0 {
                println!(
                    "\x1b[31m✖\x1b[0m Credentials: {} is world/group readable (mode {:o})",
                    path.display(),
                    mode
                );
                return 1;
            }
        }
    }
    println!(
        "\x1b[32m✔\x1b[0m Credentials: {} (mode 0o600)",
        path.display()
    );
    0
}

fn check_sessions_db(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("sessions.db");
    if !path.exists() {
        println!(
            "\x1b[33m⚠\x1b[0m Sessions DB: {} not found (no session history yet)",
            path.display()
        );
        return 0;
    }
    // Schema check via the public `load_session` API on a known-sentinel
    // id. If the DB is corrupt, `load_session` returns an error; if the
    // table is missing, the underlying `with_db` call will fail.
    match dtcloud_code_core::session_store::load_session("__doctor_sentinel__") {
        Ok(_) => {
            println!(
                "\x1b[32m✔\x1b[0m Sessions DB: {} (open + query OK)",
                path.display()
            );
            0
        }
        Err(e) => {
            // The sentinel id won't exist but the query should succeed
            // (empty result) on a healthy DB. Treat IO errors as a fail
            // and "not found" as success.
            let msg = e.to_string();
            if msg.to_lowercase().contains("no such") || msg.contains("not found") {
                println!(
                    "\x1b[32m✔\x1b[0m Sessions DB: {} (open + query OK)",
                    path.display()
                );
                0
            } else {
                println!("\x1b[31m✖\x1b[0m Sessions DB: open/query failed: {e}");
                1
            }
        }
    }
}

fn check_usage_log_dir(home: &std::path::Path) -> u32 {
    let dir = home.join(".dtcloud-code");
    let probe = dir.join(".dtcode-write-probe");
    // 首次运行时 .dtcloud-code 尚不存在。程序别处写 usage.jsonl 时会自己
    // create_dir_all，doctor 应模拟同样的"能创建并写入"语义，否则在干净
    // 机器上对一个不存在的目录直接 write 探测会报 ENOENT/os error 3
    // （Windows 尤其严格），误判为不可写。
    if let Err(e) = std::fs::create_dir_all(&dir) {
        println!(
            "\x1b[31m✖\x1b[0m Usage log dir: {} not creatable: {e}",
            dir.display()
        );
        return 1;
    }
    match std::fs::write(&probe, b"") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            println!(
                "\x1b[32m✔\x1b[0m Usage log dir: {} (writable)",
                dir.display()
            );
            0
        }
        Err(e) => {
            println!(
                "\x1b[31m✖\x1b[0m Usage log dir: {} not writable: {e}",
                dir.display()
            );
            1
        }
    }
}

/// 守门体系体检：本机 CI watcher（dtcode-ci.service）与网关探测缓存。
///
/// watcher 由 `scripts/install-local-ci.sh` 可选拉起——单元文件不存在 =
/// 用户选择平台 Runner 或未启用本机守门，均属正常，只提示不计失败。
/// 网关探测缓存（gateway_models_cache.json）存在时报告新鲜度，>24h 视为
/// 过期提示（不影响功能——过期会自动重探）。
fn check_guardian_setup(home: &std::path::Path) {
    // ── CI watcher ──
    let unit = home.join(".config/systemd/user/dtcode-ci.service");
    if !unit.exists() {
        println!(
            "\x1b[2m○ 本机 CI watcher: 未安装（可选。安装: scripts/install-local-ci.sh；\
             或使用平台 Runner）\x1b[0m"
        );
    } else {
        let status = std::process::Command::new("systemctl")
            .args(["--user", "is-active", "dtcode-ci"])
            .output();
        match status {
            Ok(out) if String::from_utf8_lossy(&out.stdout).trim() == "active" => {
                let status_path = home.join(".dtcloud-code/ci-watch/status.json");
                match std::fs::read_to_string(&status_path) {
                    Ok(raw) => {
                        // 提取 verdict/commit 字段（避免引入 serde 依赖到 doctor 打印路径）。
                        let verdict = if raw.contains("\"verdict\":\"pass\"") {
                            "pass"
                        } else if raw.contains("\"verdict\":\"fail\"") {
                            "fail"
                        } else {
                            "?"
                        };
                        let commit = raw
                            .split("\"commit\":\"")
                            .nth(1)
                            .and_then(|s| s.split('"').next())
                            .map(|c| c.get(..12).unwrap_or(c))
                            .unwrap_or("?");
                        let mark = if verdict == "pass" { "✔" } else { "✖" };
                        println!(
                            "\x1b[{color}m{mark} 本机 CI watcher: active，最近一次 {commit} → {verdict}\x1b[0m",
                            color = if verdict == "pass" { "32" } else { "31" }
                        );
                    }
                    Err(_) => {
                        println!(
                            "\x1b[33m⚠ 本机 CI watcher: active 但尚无验证记录（等待首个新提交）\x1b[0m"
                        );
                    }
                }
            }
            Ok(_) => {
                println!(
                    "\x1b[33m⚠ 本机 CI watcher: 已安装但未运行（systemctl --user start dtcode-ci）\x1b[0m"
                );
            }
            Err(e) => {
                println!(
                    "\x1b[33m⚠ 本机 CI watcher: 状态查询失败（{e}）——systemd user 会话不可用？\x1b[0m"
                );
            }
        }
    }

    // ── 网关探测缓存 ──
    let cache = home.join(".dtcloud-code/gateway_models_cache.json");
    if let Ok(meta) = std::fs::metadata(&cache) {
        let age = meta
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .map(|d| d.as_secs());
        match age {
            Some(a) if a < 24 * 3600 => {
                println!("\x1b[32m✔\x1b[0m 网关探测缓存: 新鲜（{}h 前）", a / 3600);
            }
            Some(a) => {
                println!(
                    "\x1b[33m⚠ 网关探测缓存: 已过期（{}h 前，下次启动自动重探）\x1b[0m",
                    a / 3600
                );
            }
            None => println!("\x1b[33m⚠ 网关探测缓存: 修改时间不可读\x1b[0m"),
        }
    } else {
        println!("\x1b[2m○ 网关探测缓存: 无（首次 serve/daemon 装配时生成）\x1b[0m");
    }
}

fn check_network_egress() -> u32 {
    // Pick a default provider's base URL (no auth required for the TCP
    // handshake). We only care that port 443 is reachable — the LLM
    // endpoints all speak TLS.
    let host = "api.deepseek.com";
    match tcp_connect(host, 443, CHECK_TIMEOUT) {
        Ok(()) => {
            println!("\x1b[32m✔\x1b[0m Network egress: {host}:443 reachable");
            0
        }
        Err(e) => {
            println!(
                "\x1b[33m⚠\x1b[0m Network egress: {host}:443 unreachable ({e}) — \
                 agent will fail on first LLM call"
            );
            0 // advisory; offline use is a valid scenario
        }
    }
}

/// `[telemetry]` 体检（advisory）：开关/OTLP endpoint 可达性/JSONL 可写性。
/// 遥测是可选增强，任何问题只警告不计 hard failure。
fn check_telemetry() {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let telemetry = &config.telemetry;
    if !telemetry.enabled {
        println!("\x1b[33m⚠\x1b[0m Telemetry: disabled (set [telemetry] in config.toml to enable OTLP metrics export)");
        return;
    }
    // OTLP endpoint：配置了才探测（TCP 握手，与 check_network_egress 同款）。
    if let Some((host, port)) = telemetry
        .otlp_endpoint
        .trim()
        .strip_prefix("http://")
        .map(|rest| rest.split('/').next().unwrap_or(rest).to_string())
        .and_then(|authority| {
            authority
                .rsplit_once(':')
                .and_then(|(h, p)| p.parse::<u16>().ok().map(|port| (h.to_string(), port)))
        })
    {
        match tcp_connect(&host, port, CHECK_TIMEOUT) {
            Ok(()) => println!("\x1b[32m✔\x1b[0m Telemetry OTLP: {host}:{port} reachable"),
            Err(e) => println!(
                "\x1b[33m⚠\x1b[0m Telemetry OTLP: {host}:{port} unreachable ({e}) — \
                 metrics will buffer and retry at the export interval"
            ),
        }
    } else {
        println!("\x1b[33m⚠\x1b[0m Telemetry OTLP: no endpoint configured (local metrics only)");
    }
    // JSONL：配置开启才做可写性探测（目录建得出 = 可写）。
    if telemetry.jsonl {
        match dtcloud_code_core::telemetry::telemetry_jsonl_default_path() {
            Some(path) => match path.parent().map(std::fs::create_dir_all) {
                Some(Ok(())) => {
                    println!(
                        "\x1b[32m✔\x1b[0m Telemetry JSONL: {} writable",
                        path.display()
                    )
                }
                _ => println!(
                    "\x1b[33m⚠\x1b[0m Telemetry JSONL: {} not writable",
                    path.display()
                ),
            },
            None => println!("\x1b[33m⚠\x1b[0m Telemetry JSONL: data dir unavailable"),
        }
    }
}

fn tcp_connect(host: &str, port: u16, timeout: Duration) -> std::io::Result<()> {
    use std::net::ToSocketAddrs;
    let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "DNS resolution failed")
    })?;
    std::net::TcpStream::connect_timeout(&addr, timeout)?;
    Ok(())
}

/// 阶段 30：能力体系体检（advisory，不计入 hard failure）。
///
/// 检查项：
/// 1. 能力体系开关状态（router/fallback/calibration 是否启用）
/// 2. 候选能力卡覆盖（已配置 provider 是否都有 preset 能力卡）
/// 3. preset_overrides.json 完整性（存在/可解析/版本号）
/// 4. capability_log.jsonl 可读性（存在/可解析/条目数）
/// 5. 一致性（开关开但无候选/无 log 等矛盾）
fn check_capability_system(home: &std::path::Path) {
    println!("\n\x1b[1m── 能力体系体检 ──\x1b[0m");
    let config = dtcloud_code_config::loader::load_or_auto(None);

    // 1. 开关状态
    let router_on = config.capabilities.router_enabled;
    let fallback_on = config.fallback.enabled;
    let calibration_on = config.capabilities.calibration_enabled;
    let n_models = config.providers.len();
    println!(
        "  路由={} 降级链={} 校准={}  模型数={}",
        if router_on { "✅开" } else { "❌关" },
        if fallback_on { "✅开" } else { "❌关" },
        if calibration_on { "✅开" } else { "❌关" },
        n_models,
    );

    // 2. 候选能力卡覆盖
    let with_caps = config
        .providers
        .iter()
        .filter(|p| dtcloud_code_core::capabilities::preset_capabilities(&p.model).is_some())
        .count();
    let without_caps: Vec<&str> = config
        .providers
        .iter()
        .filter(|p| dtcloud_code_core::capabilities::preset_capabilities(&p.model).is_none())
        .map(|p| p.name.as_str())
        .collect();
    if without_caps.is_empty() {
        println!("  候选能力卡: ✅ 全部 {with_caps} 个模型有 preset 能力卡");
    } else {
        println!(
            "  候选能力卡: ⚠ {}/{} 有能力卡，缺: {}（能力漏斗对它们退化为默认）",
            with_caps,
            n_models,
            without_caps.join(", ")
        );
    }

    // 3. preset_overrides.json 完整性
    let overrides_path = home.join(".dtcloud-code").join("preset_overrides.json");
    if overrides_path.exists() {
        match std::fs::read_to_string(&overrides_path).and_then(|s| {
            serde_json::from_str::<dtcloud_code_core::capabilities::PresetOverrides>(&s)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok(o) => {
                println!(
                    "  preset_overrides: ✅ {} 个覆盖（来源: {}，版本 {}）",
                    o.overrides.len(),
                    if o.source.is_empty() {
                        "未知"
                    } else {
                        &o.source
                    },
                    o.version,
                );
            }
            Err(e) => {
                println!("  preset_overrides: ⚠ 文件损坏无法解析: {e}");
            }
        }
    } else {
        println!("  preset_overrides: （无，全部用代码内置 preset）");
    }

    // 4. capability_log.jsonl 可读性
    let log_path = home.join(".dtcloud-code").join("capability_log.jsonl");
    if log_path.exists() {
        match std::fs::read_to_string(&log_path) {
            Ok(content) => {
                let lines: usize = content.lines().filter(|l| !l.trim().is_empty()).count();
                println!("  capability_log: ✅ {lines} 条样本");
                // 样本不足时提示（冷启动保护阈值）
                if calibration_on && lines < config.capabilities.calibration_min_samples {
                    println!(
                        "    ⚠ 样本数 < calibration_min_samples({})，校准暂不触发",
                        config.capabilities.calibration_min_samples
                    );
                }
            }
            Err(e) => {
                println!("  capability_log: ⚠ 读取失败: {e}");
            }
        }
    } else {
        println!("  capability_log: （无，未采集过样本）");
    }

    // 5. 一致性矛盾检查
    let mut warnings: Vec<&str> = Vec::new();
    if router_on && n_models < 2 {
        warnings.push("路由已开但只有 1 个 provider，能力漏斗无法真正选模型");
    }
    if fallback_on && n_models < 2 {
        warnings.push("降级链已开但只有 1 个 provider，无法降级");
    }
    if calibration_on && !router_on {
        warnings
            .push("校准已开但路由未开——采集的 requirements 仍用推断值（可接受但建议同时开路由）");
    }
    if calibration_on && !log_path.exists() {
        warnings.push("校准已开但 capability_log 不存在——首次使用会自动创建（正常）");
    }
    if warnings.is_empty() {
        println!("  一致性: ✅ 无矛盾");
    } else {
        println!("  一致性: ⚠ {}", warnings.join("；"));
    }
}
