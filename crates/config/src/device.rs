//! 设备身份：设备 ID（`~/.dtcloud-code/device-id`，首次生成 UUID 持久化）
//! 与设备名（config `device_name` > 主机名兜底）——免费网关 `x-device-id` /
//! `x-device-name` 请求头与激活查询参数的唯一来源。
//!
//! 参考姊妹项目 dtcloud_work_buddy 的 `crates/config/src/device.rs` 移植，
//! 存储路径改为本产品数据目录（两产品各自一份设备身份与网关额度，
//! 互不共享）。设备 ID 是随机 UUID、不含机器信息（非敏感）；读写失败
//! 返回 None——请求会被网关拒认，但不阻塞本地配置加载。

/// 主机名兜底：HOSTNAME / COMPUTERNAME 环境变量 > Windows API > /etc/hostname，
/// 都取不到返回空串（provider 层对空标识不注入头）。
fn hostname_fallback() -> String {
    for key in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(h) = std::env::var(key) {
            let h = h.trim().to_string();
            if !h.is_empty() {
                return h;
            }
        }
    }
    #[cfg(windows)]
    if let Some(h) = windows_hostname() {
        return h;
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

/// 重试分配的上限（UTF-16 单元）：DNS 主机名规范上限 255 字符（连终止符 256），
/// 留出余量，同时防止 API 回报异常大的 required length 时被诱导分配巨量内存。
#[cfg(windows)]
const MAX_HOSTNAME_UNITS: usize = 4096;

/// 把 `GetComputerNameExW` 写好的 UTF-16 缓冲解码成主机名。
///
/// `len` 超过缓冲容量时返回 None——显式边界检查，不依赖「成功时 len 一定不超
/// 容量」这条 FFI 契约，切片永远不会越界 panic。首尾 NUL 与空白一并剥掉（实测
/// 成功路径的 len **不含** NUL，而 ERROR_MORE_DATA 回报的 required **含** NUL；
/// 这里不依赖该差异）；剥完为空串返回 None（与旧实现的空串语义一致）。
#[cfg(any(windows, test))]
fn decode_hostname_units(buf: &[u16], len: usize) -> Option<String> {
    if len > buf.len() {
        return None;
    }
    let decoded = String::from_utf16_lossy(&buf[..len]);
    let name = decoded.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!name.is_empty()).then(|| name.to_string())
}

/// 单次 `GetComputerNameExW` 调用。`Ok(..)` 为成功（名字为空时是 `Ok(None)`）；
/// `Err(required)` 表示缓冲区不足（ERROR_MORE_DATA），`required` 是 API 回报的
/// 所需单元数——它会**大于**传入容量，调用方必须按它重新分配后再试。
#[cfg(windows)]
fn query_dns_hostname(buf: &mut [u16]) -> std::result::Result<Option<String>, u32> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_MORE_DATA};
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameDnsHostname, GetComputerNameExW,
    };
    let Ok(mut len) = u32::try_from(buf.len()) else {
        return Ok(None);
    };
    // SAFETY: buf 是合法可写切片，len 初值为其容量；API 至多写入 len 个 UTF-16 单元。
    let ok = unsafe { GetComputerNameExW(ComputerNameDnsHostname, buf.as_mut_ptr(), &mut len) };
    if ok == 0 {
        // SAFETY: GetLastError 无前置条件，只读线程的最近错误码。
        let err = unsafe { GetLastError() };
        return if err == ERROR_MORE_DATA {
            Err(len)
        } else {
            Ok(None)
        };
    }
    Ok(decode_hostname_units(buf, len as usize))
}

/// Windows 下 env 可能被沙箱/服务环境裁掉（无 COMPUTERNAME），直接问系统。
///
/// 256 单元的栈缓冲对 DNS 主机名（≤255 字符）通常一次就够；容量不足时按 API
/// 回报的 required length 重新分配并重试一次，而不是像旧实现那样直接放弃
/// 主机名。解码与边界检查收敛在 `decode_hostname_units`。
#[cfg(windows)]
fn windows_hostname() -> Option<String> {
    let mut stack = [0u16; 256];
    match query_dns_hostname(&mut stack) {
        Ok(name) => name,
        Err(required) => {
            let required = required as usize;
            if required == 0 || required > MAX_HOSTNAME_UNITS {
                return None;
            }
            let mut heap = vec![0u16; required];
            query_dns_hostname(&mut heap).ok().flatten()
        }
    }
}

/// 设备名产品前缀：网关管理后台一眼识别 DTCloud 设备（区别于姊妹产品
/// work_buddy 等其他接入方）。所有来源（用户配置/主机名兜底）统一加前缀。
const DEVICE_NAME_PREFIX: &str = "dc_";

/// 有效设备名：用户配置的 `device_name` 优先，空则回退主机名，统一加
/// `dc_` 产品前缀后发出。发给免费网关的 `x-device-name`（管理后台认设备
/// 用），空串时 provider 不注入头。配置读取失败（如 TOML 损坏）时同样
/// 回退主机名。
#[must_use]
pub fn effective_device_name() -> String {
    let configured = crate::loader::load(None, None)
        .ok()
        .and_then(|cfg| cfg.device_name);
    let resolved = resolve_device_name(configured.as_deref());
    if resolved.is_empty() {
        String::new()
    } else {
        format!("{DEVICE_NAME_PREFIX}{resolved}")
    }
}

/// `effective_device_name` 的纯函数核心（测试用）：配置值 trim 后非空即用，
/// 否则主机名兜底。
pub(crate) fn resolve_device_name(configured: Option<&str>) -> String {
    configured
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(hostname_fallback)
}

/// 本机数据目录（`~/.dtcloud-code`；HOME 不可解析时 None）。
fn data_dir() -> Option<std::path::PathBuf> {
    Some(crate::loader::home_dir()?.join(".dtcloud-code"))
}

/// 本机设备 ID（免费网关配额用）：`~/.dtcloud-code/device-id`，首次调用
/// 生成 UUID 并持久化，之后复用。注意首次调用有写盘副作用——只在
/// provider 装配/激活查询时调用，配置加载路径不得触碰。
#[must_use]
pub fn device_id() -> Option<String> {
    let dir = data_dir()?;
    let path = dir.join("device-id");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let id = existing.trim();
        if !id.is_empty() {
            return Some(id.to_string());
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, format!("{id}\n")).is_ok() {
        return Some(id);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 纯函数核心：配置值优先（含 trim），空/None 落主机名兜底。
    #[test]
    fn resolve_device_name_prefers_configured() {
        assert_eq!(resolve_device_name(Some("  my-laptop ")), "my-laptop");
        assert_eq!(resolve_device_name(Some("   ")), hostname_fallback());
        assert_eq!(resolve_device_name(None), hostname_fallback());
    }

    /// 对外设备名统一携带 dc_ 产品前缀（网关后台识别 DTCloud 设备；
    /// 用户配置与主机名兜底两条来源都覆盖）。HOME 指向空目录隔离用户配置。
    #[test]
    #[serial_test::serial]
    fn effective_device_name_carries_dc_prefix() {
        let tmp = std::env::temp_dir().join(format!("dtcode-devname-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let prev_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &tmp);
        let restore = |prev: Option<String>| match prev {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        };

        let name = effective_device_name();
        assert!(name.starts_with("dc_"), "设备名必须带 dc_ 产品前缀：{name}");
        assert!(name.len() > 3, "前缀之外须有实际名字（主机名兜底）：{name}");

        restore(prev_home);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// 主机名兜底至少非空（本测试机必有 HOSTNAME/COMPUTERNAME 之一）。
    #[test]
    fn hostname_fallback_is_usable() {
        let host = hostname_fallback();
        assert!(
            !host.is_empty(),
            "HOSTNAME/COMPUTERNAME/hostname 至少一项可用"
        );
    }

    // ── decode_hostname_units（GetComputerNameExW 缓冲解码）─────────────

    /// 解码必须把 NUL 与首尾空白一起剥掉：旧实现只 trim()，而 NUL 不是空白，
    /// 一旦 API 在 len 里带上终止符就会残留在设备名里并随 `x-device-name`
    /// 头发出去。（本机实测成功路径 len 不含 NUL——见 `windows_hostname_is_clean`，
    /// 此处按「不依赖该契约」处理。）
    #[test]
    fn decode_hostname_strips_nul_and_whitespace() {
        let buf: Vec<u16> = "  DESKTOP-1 \0\0".encode_utf16().collect();
        let len = buf.len();
        assert_eq!(
            decode_hostname_units(&buf, len).as_deref(),
            Some("DESKTOP-1")
        );
    }

    /// 回归：len 超出缓冲容量时必须返回 None，绝不能切越界 panic。
    /// （旧实现直接 `&buf[..len as usize]`，只靠「成功时 len 不超容量」这条
    /// FFI 契约兜底；这里把该契约变成显式检查。）
    #[test]
    fn decode_hostname_rejects_len_beyond_buffer() {
        let buf: Vec<u16> = "HOST".encode_utf16().collect();
        assert_eq!(decode_hostname_units(&buf, buf.len() + 1), None);
        assert_eq!(decode_hostname_units(&buf, usize::MAX), None);
    }

    /// 只解码前 len 个单元：缓冲区比名字长（API 复用缓冲）时不得把尾部垃圾带上。
    #[test]
    fn decode_hostname_reads_only_len_units() {
        let buf: Vec<u16> = "HOSTXXXX".encode_utf16().collect();
        assert_eq!(decode_hostname_units(&buf, 4).as_deref(), Some("HOST"));
    }

    /// 全 NUL / 全空白 / 零长度 → None（与旧实现的空串语义一致：空串不注入头）。
    #[test]
    fn decode_hostname_rejects_blank_and_empty() {
        assert_eq!(decode_hostname_units(&[], 0), None);
        assert_eq!(decode_hostname_units(&[0u16; 4], 4), None);
        let blank: Vec<u16> = "   ".encode_utf16().collect();
        assert_eq!(decode_hostname_units(&blank, blank.len()), None);
    }

    /// 真机取证：Windows API 返回的主机名必须干净（非空、无 NUL、无首尾空白）。
    #[test]
    #[cfg(windows)]
    fn windows_hostname_is_clean() {
        let name = windows_hostname().expect("GetComputerNameExW 必须返回主机名");
        assert!(!name.is_empty(), "主机名不得为空");
        assert!(!name.contains('\0'), "结尾 NUL 必须剥掉：{name:?}");
        assert_eq!(name.trim(), name, "首尾空白必须剥掉：{name:?}");
        assert!(name.chars().count() <= 255, "DNS 主机名上限 255：{name:?}");
    }

    /// 真机取证：容量不足时 API 必须走 ERROR_MORE_DATA 并回报 required length，
    /// 按 required 重新分配后重试要能拿到与正常路径一致的主机名——这就是
    /// 「显式处理 required length」这条补强的可执行证据。
    #[test]
    #[cfg(windows)]
    fn query_dns_hostname_reports_required_length_and_retry_matches() {
        let mut tiny = [0u16; 1];
        match query_dns_hostname(&mut tiny) {
            Err(required) => {
                assert!(
                    required as usize > tiny.len(),
                    "required 应大于传入容量：{required}"
                );
                let mut heap = vec![0u16; required as usize];
                let retried = query_dns_hostname(&mut heap)
                    .ok()
                    .flatten()
                    .expect("按 required 分配后重试应成功");
                assert_eq!(
                    Some(retried),
                    windows_hostname(),
                    "重试路径与常规路径必须得到同一主机名"
                );
            }
            Ok(other) => panic!("1 个单元放不下主机名 + 终止符：{other:?}"),
        }
    }

    /// device_id：HOME 指向临时目录 → 首次生成并落盘、复用同值；
    /// 随机 UUID 形态（8-4-4-4-12）。
    #[test]
    #[serial_test::serial]
    fn device_id_generates_persists_and_reuses() {
        let tmp = std::env::temp_dir().join(format!("dtcode-dev-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let prev_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &tmp);
        let restore = |prev: Option<String>| match prev {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        };

        let first = device_id().expect("首次生成 device id");
        assert_eq!(first.len(), 36, "UUID v4 标准长度 36（含连字符）");
        assert_eq!(first.matches('-').count(), 4);
        // 落盘且复用同值。
        assert!(tmp.join(".dtcloud-code").join("device-id").exists());
        assert_eq!(device_id().as_deref(), Some(first.as_str()));

        restore(prev_home);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
