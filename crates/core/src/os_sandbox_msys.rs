//! msys 命名对象放行（Git Bash × Windows 沙箱兼容层）。
//!
//! Git Bash(msys2) 启动时在 `\BaseNamedObjects` 下创建自己的对象目录
//! （`msys-2.0S5-<install-hash>`，内含共享内存/互斥等），Low IL 进程
//! 无权创建/访问 → 受限 bash 启动即 fatal（二期已知限制的根因）。
//!
//! 放行方案（对标 mcode/Anthropic windows 沙箱的兼容层思路）：
//! 1. 枚举当前会话 `BaseNamedObjects` 下的 msys-* 对象（不存在则先以
//!    Medium 权限 spawn 一次 bash 让其创建——对象随安装持久存在）；
//! 2. 对 msys 目录及其内部子对象逐个打 Low 完整性标签——Low bash 即可
//!    创建/访问自己的共享设施。
//!
//! 边界：**只放行 msys-\* 子树**，绝不动 `BaseNamedObjects` 根目录标签
//! （否则 Low 进程可创建任意命名对象、伪造其他进程的 IPC，等于拆掉
//! 整个对象命名空间的安全墙）。标签同样"只放宽"，Medium 侧不受影响。

use std::ffi::c_void;

use crate::os_sandbox_win::{OwnedHandle, RawHandle};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::{GetSecurityDescriptorSacl, ACL, LABEL_SECURITY_INFORMATION};

// ───────────────────── ntdll FFI（命名对象枚举/打开） ─────────────────────

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: RawHandle,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

#[repr(C)]
struct ObjectDirectoryInformation {
    name: UnicodeString,
    type_name: UnicodeString,
}

#[allow(non_snake_case)]
#[link(name = "ntdll")]
extern "system" {
    fn NtOpenDirectoryObject(
        directory_handle: *mut RawHandle,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
    ) -> i32;
    fn NtQueryDirectoryObject(
        directory_handle: RawHandle,
        buffer: *mut c_void,
        length: u32,
        return_single_entry: i32,
        restart_scan: i32,
        context: *mut u32,
        return_length: *mut u32,
    ) -> i32;
    fn NtOpenSection(
        section_handle: *mut RawHandle,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
    ) -> i32;
    fn NtOpenMutant(
        mutant_handle: *mut RawHandle,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
    ) -> i32;
    fn NtOpenEvent(
        event_handle: *mut RawHandle,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
    ) -> i32;
    fn NtOpenSemaphore(
        semaphore_handle: *mut RawHandle,
        desired_access: u32,
        object_attributes: *mut ObjectAttributes,
    ) -> i32;
    fn NtSetSecurityObject(
        handle: RawHandle,
        security_information: u32,
        security_descriptor: *mut c_void,
    ) -> i32;
}

#[allow(non_snake_case)]
#[link(name = "advapi32")]
extern "system" {}

const DACL_SECURITY_INFORMATION: u32 = 0x4;

const OBJ_CASE_INSENSITIVE: u32 = 0x40;
const DIRECTORY_QUERY: u32 = 0x0001;
const DIRECTORY_TRAVERSE: u32 = 0x0002;
/// 设置 LABEL_SECURITY_INFORMATION 所需句柄权限（READ_CONTROL|WRITE_DAC|WRITE_OWNER）。
const LABEL_SET_ACCESS: u32 = 0x0002_0000 | 0x0004_0000 | 0x0008_0000;
const STATUS_NO_MORE_ENTRIES: i32 = 0x8000_001Au32 as i32;

fn wide_to_string(us: &UnicodeString) -> String {
    if us.buffer.is_null() || us.length == 0 {
        return String::new();
    }
    let slice = unsafe { std::slice::from_raw_parts(us.buffer, (us.length / 2) as usize) };
    String::from_utf16_lossy(slice)
}

/// 构造 OBJECT_ATTRIBUTES（object_name 指向调用方栈上的 UnicodeString，
/// 仅在随后的 Nt* 调用期间有效）。
fn with_object_attributes<T>(path: &[u16], f: impl FnOnce(*mut ObjectAttributes) -> T) -> T {
    let mut us = UnicodeString {
        length: ((path.len() - 1) * 2) as u16,
        maximum_length: (path.len() * 2) as u16,
        buffer: path.as_ptr() as *mut u16,
    };
    let mut attrs = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: std::ptr::null_mut(),
        object_name: &mut us,
        attributes: OBJ_CASE_INSENSITIVE,
        security_descriptor: std::ptr::null_mut(),
        security_quality_of_service: std::ptr::null_mut(),
    };
    f(&mut attrs)
}

/// 打开一个命名内核对象（按枚举得到的类型名分派）；不支持的类型返回 None。
fn open_named_object(path: &str, type_name: &str) -> Option<OwnedHandle> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle: RawHandle = std::ptr::null_mut();
    let status = with_object_attributes(&wide, |attrs| unsafe {
        match type_name {
            "Directory" => NtOpenDirectoryObject(
                &mut handle,
                DIRECTORY_QUERY | DIRECTORY_TRAVERSE | LABEL_SET_ACCESS,
                attrs,
            ),
            "Section" => NtOpenSection(&mut handle, LABEL_SET_ACCESS, attrs),
            "Mutant" => NtOpenMutant(&mut handle, LABEL_SET_ACCESS, attrs),
            "Event" => NtOpenEvent(&mut handle, LABEL_SET_ACCESS, attrs),
            "Semaphore" => NtOpenSemaphore(&mut handle, LABEL_SET_ACCESS, attrs),
            // 未支持类型（SymbolicLink 等）：以哨兵状态走统一 None 出口
            _ => 0xC000_0001u32 as i32, // STATUS_UNSUCCESSFUL
        }
    });
    if status < 0 {
        if cfg!(test) {
            eprintln!(
                "OPEN-FAIL {path} ({type_name}) status=0x{:X}",
                status as u32
            );
        }
        return None;
    }
    Some(OwnedHandle(handle))
}

/// 以指定权限打开命名目录对象（read 路径与 label 路径分用）。
fn open_directory_with(path: &str, access: u32) -> Option<OwnedHandle> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut handle: RawHandle = std::ptr::null_mut();
    let status = with_object_attributes(&wide, |attrs| unsafe {
        NtOpenDirectoryObject(&mut handle, access, attrs)
    });
    if status < 0 {
        if cfg!(test) {
            eprintln!(
                "OPEN-DIR-FAIL {path} access=0x{access:X} status=0x{:X}",
                status as u32
            );
        }
        return None;
    }
    Some(OwnedHandle(handle))
}

/// 枚举命名对象目录的直接子项：`(name, type_name)`。
fn list_directory_objects(dir_path: &str) -> Vec<(String, String)> {
    let wide: Vec<u16> = dir_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut dir: RawHandle = std::ptr::null_mut();
    let status = with_object_attributes(&wide, |attrs| unsafe {
        NtOpenDirectoryObject(&mut dir, DIRECTORY_QUERY | DIRECTORY_TRAVERSE, attrs)
    });
    if status < 0 {
        return Vec::new();
    }
    let dir = OwnedHandle(dir);

    let mut entries = Vec::new();
    let mut buffer = vec![0u8; 2048];
    let mut context = 0u32;
    let mut returned = 0u32;
    loop {
        let restart = if context == 0 { 1 } else { 0 };
        let status = unsafe {
            NtQueryDirectoryObject(
                dir.raw(),
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                0,
                restart,
                &mut context,
                &mut returned,
            )
        };
        if status < 0 && status != STATUS_NO_MORE_ENTRIES {
            break;
        }
        let info = buffer.as_ptr() as *const ObjectDirectoryInformation;
        let count = (returned as usize) / std::mem::size_of::<ObjectDirectoryInformation>();
        let mut stop = false;
        for i in 0..count {
            let e = unsafe { &*info.add(i) };
            let name = wide_to_string(&e.name);
            // 空名 = 枚举终止条目
            if name.is_empty() {
                stop = true;
                break;
            }
            entries.push((name, wide_to_string(&e.type_name)));
        }
        if stop || status == STATUS_NO_MORE_ENTRIES {
            break;
        }
    }
    entries
}

/// 对内核对象句柄打 Low 完整性标签（与文件路径同一 SDDL 语义）。
fn label_kernel_object_low(handle: &OwnedHandle) -> bool {
    let sddl: Vec<u16> = "S:(ML;;NW;;;LW)\0".encode_utf16().collect();
    let mut sd: *mut c_void = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1, // SDDL_REVISION_1
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return false;
    }
    let mut sacl: *mut ACL = std::ptr::null_mut();
    let mut present = 0;
    let mut defaulted = 0;
    let ok = unsafe { GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) };
    let result = ok != 0
        && unsafe { NtSetSecurityObject(handle.raw(), LABEL_SECURITY_INFORMATION, sd) } >= 0;
    if !sd.is_null() {
        unsafe { LocalFree(sd) };
    }
    result
}

/// 目录 DACL 缺 WRITE_OWNER/WRITE_DAC（msys 只授 Everyone CC/DC/LC/SW/RC），
/// 直接开 label 权限会被拒。Owner（当前用户）隐式拥有 WRITE_DAC：
/// 1) 以 READ_CONTROL|WRITE_DAC 打开（隐式 owner 权）；
/// 2) 在 DACL 上追加当前用户 allow-ACE（RC|WD|WO）后写回；
/// 3) 重开拿 label 权，打 Low 标签。
fn label_directory_via_dacl_rewrite(path: &str) -> bool {
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;

    // 第一步：owner 隐式拥有 WRITE_DAC——用新 DACL 覆盖：
    // 保留 msys 原有 Everyone 权限（CC/DC/LC/SW/RC），补 WRITE_DAC/WRITE_OWNER
    let Some(h) = open_directory_with(
        path,
        READ_CONTROL | WRITE_DAC | DIRECTORY_QUERY | DIRECTORY_TRAVERSE,
    ) else {
        return false;
    };
    let sddl: Vec<u16> = "D:(A;;CCDCLCSWRCWDWO;;;WD) ".encode_utf16().collect();
    let mut sd: *mut c_void = std::ptr::null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return false;
    }
    let dacl_ok = unsafe { NtSetSecurityObject(h.raw(), DACL_SECURITY_INFORMATION, sd) >= 0 };
    if !sd.is_null() {
        unsafe { LocalFree(sd) };
    }
    if !dacl_ok {
        return false;
    }

    // 第二步：新 DACL 已授 label 权 → 重开打 Low 标签
    let Some(h2) = open_directory_with(
        path,
        DIRECTORY_QUERY | DIRECTORY_TRAVERSE | LABEL_SET_ACCESS,
    ) else {
        return false;
    };
    label_kernel_object_low(&h2)
}

/// 放行 msys 命名对象：返回成功打 Low 标签的对象数（0 = 未发现/全部失败）。
fn relax_msys_named_objects() -> usize {
    let mut labeled = 0;
    for (name, type_name) in list_directory_objects(r"\BaseNamedObjects") {
        if !name.starts_with("msys-") {
            continue;
        }
        let full = format!(r"\BaseNamedObjects\{name}");
        // 目录：msys 的 DACL 不授 label 权 → owner-DACL 改写路径；
        // 子对象（Section/Mutant 等）DACL 宽松，直接开+打标
        let dir_labeled = if type_name == "Directory" {
            label_directory_via_dacl_rewrite(&full)
        } else if let Some(h) = open_named_object(&full, &type_name) {
            label_kernel_object_low(&h)
        } else {
            false
        };
        if dir_labeled {
            labeled += 1;
        }
        for (child, child_type) in list_directory_objects(&full) {
            let child_full = format!("{full}\\{child}");
            if let Some(h) = open_named_object(&child_full, &child_type) {
                if label_kernel_object_low(&h) {
                    labeled += 1;
                }
            }
        }
    }
    labeled
}

/// 确保 msys 对象存在并放行（受限 bash 的前置步骤）：
/// 对象不存在时先以 Medium 权限 spawn 一次 bash 触发创建（对象随安装
/// 持久存在，该探测只在对象缺失时发生——典型是机器重启后首次）。
pub fn ensure_msys_relaxed() -> bool {
    let has_msys = list_directory_objects(r"\BaseNamedObjects")
        .iter()
        .any(|(name, _)| name.starts_with("msys-"));
    if !has_msys {
        // 失败（无 bash 等）则受限 bash 本来也起不来，交由工具层守卫报错
        let _ = std::process::Command::new("bash")
            .arg("-c")
            .arg("exit 0")
            .output();
    }
    relax_msys_named_objects() > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 发现测试：打印本机 msys 对象布局并放行（跨机名称/数量不定，
    /// 只断言至少放行了 msys 目录本身）。仅装 Git for Windows（无 MSYS2）
    /// 的机器上 `\BaseNamedObjects` 没有 msys-* 对象可放行——此时退化为
    /// 环境探测输出并跳过，不算失败。
    #[test]
    fn discover_and_relax_msys_objects() {
        let _ = std::process::Command::new("bash")
            .arg("-c")
            .arg("exit 0")
            .output();
        let top = list_directory_objects(r"\BaseNamedObjects");
        let msys: Vec<_> = top.iter().filter(|(n, _)| n.starts_with("msys-")).collect();
        eprintln!("MSYS top-level: {msys:?}");
        for (name, ty) in &msys {
            let full = format!(r"\BaseNamedObjects\{name}");
            eprintln!(
                "MSYS {name} ({ty}) children: {:?}",
                list_directory_objects(&full)
            );
        }
        if msys.is_empty() {
            eprintln!(
                "no msys-* named objects on this machine (Git-for-Windows-only install?); skipping relax assertions"
            );
            return;
        }
        let labeled = relax_msys_named_objects();
        eprintln!("MSYS objects labeled low: {labeled}");
        assert!(labeled > 0, "should label at least the msys directory");
    }
}
