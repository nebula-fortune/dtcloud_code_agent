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

/// Windows 下 env 可能被沙箱/服务环境裁掉（无 COMPUTERNAME），直接问系统。
#[cfg(windows)]
fn windows_hostname() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameDnsHostname, GetComputerNameExW,
    };
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: buf 是合法可写切片，len 初值为其容量；API 写入至多 len 个 UTF-16 单元。
    let ok = unsafe { GetComputerNameExW(ComputerNameDnsHostname, buf.as_mut_ptr(), &mut len) };
    if ok == 0 {
        return None;
    }
    let name = String::from_utf16_lossy(&buf[..len as usize])
        .trim()
        .to_string();
    (!name.is_empty()).then_some(name)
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
