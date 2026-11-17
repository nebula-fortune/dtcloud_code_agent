//! OS 沙箱二期：Windows 实装（restricted token + Low integrity）。
//!
//! 机制（对标 Anthropic sandbox-runtime 的 Windows 路线，纯 FFI 无 COM）：
//! - **restricted token**：`CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)` 去掉
//!   SeBackup/SeRestore/SeTakeOwnership 等特权，防止靠特权绕过 DACL；
//! - **Low integrity**：子进程主令牌降到 Low IL（"No Write Up"）——普通
//!   Medium IL 文件全盘不可写（含 TEMP、用户目录），实现 read_only；
//! - **workspace_write 的写授权**：对授权根（工作区/额外可写根/TEMP）
//!   递归打 Low 完整性标签（SDDL `S:(ML;;NW;;;LW)`，带 OI/CI 继承），
//!   Low IL 子进程即可写这些位置；保护基名（.git 等）不打标 → 保持只读。
//!   标签只放宽（Medium 进程写 Low 对象是允许的"write down"），不恢复
//!   也不影响用户自身进程。
//!
//! 与 Linux 不同，Windows 没有 pre_exec 挂点：token 必须在进程创建时
//! 传入，因此 spawn 走本模块的 `CreateProcessAsUserW` 封装（bash 工具在
//! 沙箱启用时改走这里，替代 `std::process::Command`）。
//!
//! 已知限制：标注是对既有文件的**递归遍历**（landlock 一期同款枚举语义），
//! 大工作区首次 prepare 有 IO 成本；沙箱运行期间工作区外新建的文件不受
//! 标签影响（自然保持 Medium=不可写，行为正确，只是"新文件可写"仅限
//! 已标注目录内）。

use crate::os_sandbox::{OsSandboxMode, OsSandboxPolicy, PROTECTED_BASENAMES};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

use windows_sys::core::{PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AllocateAndInitializeSid, CreateRestrictedToken, FreeSid, GetSecurityDescriptorSacl,
    SetTokenInformation, TokenIntegrityLevel, ACL, DISABLE_MAX_PRIVILEGE,
    LABEL_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES, SID_IDENTIFIER_AUTHORITY,
    TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken,
    TerminateProcess, WaitForSingleObject, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
};

pub(crate) type RawHandle = *mut core::ffi::c_void;

/// 自有句柄：Drop 关闭。裸指针本身非 Send——跨线程移动经 [`SendHandle`]。
pub(crate) struct OwnedHandle(pub(crate) RawHandle);

impl OwnedHandle {
    pub(crate) fn raw(&self) -> RawHandle {
        self.0
    }
    fn is_invalid(&self) -> bool {
        self.0.is_null() || self.0 == INVALID_HANDLE_VALUE
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.is_invalid() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

// SAFACY 注：读端 OwnedHandle move 进读取线程——句柄是内核对象的透明引用，
// 跨线程访问由内核序列化，所有权唯一，无数据竞争面。
unsafe impl Send for OwnedHandle {}

fn last_error() -> u32 {
    unsafe { windows_sys::Win32::Foundation::GetLastError() }
}

fn win_err(context: &str) -> io::Error {
    io::Error::other(format!("{context} failed: Win32 error {}", last_error()))
}

// ───────────────────── 准备：标注 + restricted token ─────────────────────

/// 对单个路径打 Low 完整性标签（SACL 继承标志让新建子对象自动继承）。
fn label_low(path: &Path) -> io::Result<()> {
    let mut wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // S:(ML;;NW;;;LW)：mandatory label，No-Write-Up，Low level；
    // SACL ACE 的继承位（OI|CI）由 SetNamedSecurityInfo 按 SE_SACL 保护目录传播
    let sddl: Vec<u16> = "S:(ML;;NW;;;LW)\0".encode_utf16().collect();
    let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1, // SDDL_REVISION_1
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(win_err("ConvertStringSecurityDescriptor"));
    }
    let mut sacl: *mut ACL = std::ptr::null_mut();
    let mut present = 0;
    let mut defaulted = 0;
    let ok = unsafe { GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) };
    let result = if ok == 0 {
        Err(win_err("GetSecurityDescriptorSacl"))
    } else {
        // 参数序：owner, group, DACL, SACL
        let rc = unsafe {
            SetNamedSecurityInfoW(
                wide.as_mut_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                sacl,
            )
        };
        if rc != 0 {
            Err(io::Error::other(format!(
                "SetNamedSecurityInfoW({path:?}) failed: Win32 error {rc}"
            )))
        } else {
            Ok(())
        }
    };
    if !sd.is_null() {
        unsafe { LocalFree(sd) };
    }
    result
}

/// 递归标注目录树（跳过保护基名）。失败条目静默跳过——沙箱宁可少授权。
fn label_tree_low(root: &Path) {
    let name_protected = root
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| PROTECTED_BASENAMES.contains(&n));
    if name_protected {
        return;
    }
    if label_low(root).is_err() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            label_tree_low(&path);
        } else {
            let _ = label_low(&path);
        }
    }
}

/// Windows 沙箱句柄：restricted + Low IL 主令牌。
pub struct WindowsPrepared {
    token: OwnedHandle,
}

/// 准备：按档位标注授权根 + 创建 restricted token（降 Low IL）。
pub fn prepare(policy: &OsSandboxPolicy) -> io::Result<WindowsPrepared> {
    if policy.mode == OsSandboxMode::WorkspaceWrite {
        // 授权根与 Linux 侧同一语义：工作区（保护基名枚举规避）+ 额外根 + TEMP
        let workspace = policy.workspace_root.canonicalize().ok();
        if let Some(ws) = workspace {
            let has_protected = std::fs::read_dir(&ws)
                .map(|entries| {
                    entries.filter_map(|e| e.ok()).any(|e| {
                        e.file_name()
                            .to_str()
                            .is_some_and(|n| PROTECTED_BASENAMES.contains(&n))
                    })
                })
                .unwrap_or(false);
            if has_protected {
                if let Ok(entries) = std::fs::read_dir(&ws) {
                    for entry in entries.flatten() {
                        label_tree_low(&entry.path());
                    }
                }
            } else {
                label_tree_low(&ws);
            }
        }
        for extra in &policy.extra_writable {
            if let Ok(p) = extra.canonicalize() {
                label_tree_low(&p);
            }
        }
        let temp = std::env::temp_dir()
            .canonicalize()
            .unwrap_or_else(|_| std::env::temp_dir());
        label_tree_low(&temp);
    }
    // read_only：不标注任何位置 → Low IL 子进程全盘不可写

    unsafe {
        let mut process_token: HANDLE = std::ptr::null_mut();
        // CreateProcessAsUser 要求令牌具备 ASSIGN_PRIMARY|DUPLICATE|QUERY|
        // ADJUST_DEFAULT|ADJUST_SESSIONID；从进程令牌按全集打开
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE
                | TOKEN_QUERY
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_ADJUST_SESSIONID,
            &mut process_token,
        ) == 0
        {
            return Err(win_err("OpenProcessToken"));
        }
        let process_token = OwnedHandle(process_token);

        // 去特权（SeBackup/SeRestore/SeDebug 等全部禁用）
        let mut restricted: HANDLE = std::ptr::null_mut();
        if CreateRestrictedToken(
            process_token.raw(),
            DISABLE_MAX_PRIVILEGE,
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut restricted,
        ) == 0
        {
            return Err(win_err("CreateRestrictedToken"));
        }
        let restricted = OwnedHandle(restricted);

        // 降 Low integrity：SID = S-1-16-4096
        let authority = SID_IDENTIFIER_AUTHORITY {
            Value: [0, 0, 0, 0, 0, 16],
        };
        let mut low_sid: PSID = std::ptr::null_mut();
        const SECURITY_MANDATORY_LOW_RID: u32 = 0x1000;
        if AllocateAndInitializeSid(
            &authority,
            1,
            SECURITY_MANDATORY_LOW_RID,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut low_sid,
        ) == 0
        {
            return Err(win_err("AllocateAndInitializeSid(Low)"));
        }
        let label = TOKEN_MANDATORY_LABEL {
            Label: windows_sys::Win32::Security::SID_AND_ATTRIBUTES {
                Sid: low_sid,
                Attributes: 0,
            },
        };
        // 长度 = 结构体 + SID 实长（短了会 ERROR_INSUFFICIENT_BUFFER，
        // 此前只传结构体大小导致 IL 未真正降级——行为测试抓到）
        let sid_len = windows_sys::Win32::Security::GetLengthSid(low_sid) as usize;
        let size = std::mem::size_of::<TOKEN_MANDATORY_LABEL>() + sid_len;
        let rc = SetTokenInformation(
            restricted.raw(),
            TokenIntegrityLevel,
            &label as *const TOKEN_MANDATORY_LABEL as *const core::ffi::c_void,
            size as u32,
        );
        FreeSid(low_sid.cast());
        if rc == 0 {
            return Err(win_err("SetTokenInformation(TokenIntegrityLevel)"));
        }

        Ok(WindowsPrepared { token: restricted })
    }
}

// ───────────────────── 受限进程创建与输出收集 ─────────────────────

/// 命令输出（对齐 std::process::Output 的形状）。
pub struct RestrictedOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: Option<i32>,
}

/// 管道 = (读端, 写端)，两端独立持有；父进程的写端在 spawn 后必须立即
/// 关闭（子进程持有继承副本），读端才能在子进程退出后收到 EOF。
fn make_pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut read: HANDLE = std::ptr::null_mut();
    let mut write: HANDLE = std::ptr::null_mut();
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    if unsafe { CreatePipe(&mut read, &mut write, &sa, 0) } == 0 {
        return Err(win_err("CreatePipe"));
    }
    Ok((OwnedHandle(read), OwnedHandle(write)))
}

/// 创建受限进程。stdin 置空；stdout/stderr 可指定继承句柄（文件），
/// None 则接管道（由调用方读取）。
fn spawn_restricted(
    prepared: &WindowsPrepared,
    command_line: &str,
    cwd: Option<&Path>,
    env_pairs: &[(String, String)],
    stdout_handle: Option<RawHandle>,
    stderr_handle: Option<RawHandle>,
) -> io::Result<PROCESS_INFORMATION> {
    let mut wide_cmd: Vec<u16> = command_line
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide_cwd: Option<Vec<u16>> = cwd.map(|c| {
        c.as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    });
    // UTF-16 环境块："K=V\0...\0\0"
    let mut env_block: Vec<u16> = Vec::new();
    for (k, v) in env_pairs {
        env_block.extend(k.encode_utf16());
        env_block.push('=' as u16);
        env_block.extend(v.encode_utf16());
        env_block.push(0);
    }
    env_block.push(0);

    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = std::ptr::null_mut();
    si.hStdOutput = stdout_handle.unwrap_or(std::ptr::null_mut());
    si.hStdError = stderr_handle.unwrap_or(std::ptr::null_mut());

    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let ok = unsafe {
        CreateProcessAsUserW(
            prepared.token.raw(),
            std::ptr::null(), // lpApplicationName：命令行内解析（走 PATH 搜索）
            wide_cmd.as_mut_ptr() as PWSTR,
            std::ptr::null(),
            std::ptr::null(),
            1, // bInheritHandles
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            env_block.as_ptr() as *const core::ffi::c_void,
            wide_cwd.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()) as PCWSTR,
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(win_err("CreateProcessAsUserW(restricted)"));
    }
    Ok(pi)
}

fn read_pipe_to_end(read: &OwnedHandle) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let mut n = 0u32;
        let ok = unsafe {
            ReadFile(
                read.raw(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut n,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    out
}

/// 前台执行受限命令并收集输出（对齐 tokio Command::output 的用法）。
/// prepare 的标注成本随工作区大小线性；调用方自行决定是否缓存。
pub fn run_capture(
    policy: &OsSandboxPolicy,
    command_line: &str,
    cwd: Option<&Path>,
    env_pairs: &[(String, String)],
) -> io::Result<RestrictedOutput> {
    let prepared = prepare(policy)?;
    let (out_read, out_write) = make_pipe()?;
    let (err_read, err_write) = make_pipe()?;
    let mut pi = spawn_restricted(
        &prepared,
        command_line,
        cwd,
        env_pairs,
        Some(out_write.raw()),
        Some(err_write.raw()),
    )?;
    // 父进程写端立即关闭（子进程持有继承副本），读端才能在子进程退出后 EOF；
    // 两个读端分线程读，避免一个管道写满导致互相阻塞
    drop(out_write);
    drop(err_write);
    let err_reader = std::thread::spawn(move || read_pipe_to_end(&err_read));
    let stdout = read_pipe_to_end(&out_read);
    let stderr = err_reader.join().unwrap_or_default();

    let code = wait_process(&mut pi);
    unsafe {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    Ok(RestrictedOutput {
        stdout,
        stderr,
        code,
    })
}

/// [`run_capture`] 的可取消版本。
///
/// `run_capture` 用 INFINITE 等待子进程并阻塞读管道，调用方的 tokio 超时
/// 只会放弃等待，子进程与阻塞线程仍会继续运行。本版本另起看门线程轮询
/// `cancel`，触发后 `TerminateProcess` 结束子进程——管道随即 EOF，
/// `wait_process` 返回，阻塞任务得以释放进程句柄。
pub fn run_capture_cancellable(
    policy: &OsSandboxPolicy,
    command_line: &str,
    cwd: Option<&Path>,
    env_pairs: &[(String, String)],
    cancel: &CancellationToken,
) -> io::Result<RestrictedOutput> {
    let prepared = prepare(policy)?;
    let (out_read, out_write) = make_pipe()?;
    let (err_read, err_write) = make_pipe()?;
    let mut pi = spawn_restricted(
        &prepared,
        command_line,
        cwd,
        env_pairs,
        Some(out_write.raw()),
        Some(err_write.raw()),
    )?;
    drop(out_write);
    drop(err_write);

    // 裸指针非 Send：句柄值是进程级资源，转 usize 传给看门线程。
    let process = pi.hProcess as usize;
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let done = Arc::clone(&done);
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::Acquire) {
                if cancel.is_cancelled() {
                    unsafe {
                        TerminateProcess(process as HANDLE, 1);
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };

    let err_reader = std::thread::spawn(move || read_pipe_to_end(&err_read));
    let stdout = read_pipe_to_end(&out_read);
    let stderr = err_reader.join().unwrap_or_default();

    let code = wait_process(&mut pi);
    // 先通知看门线程退出并 join，之后才能安全关闭进程句柄。
    done.store(true, Ordering::Release);
    let _ = watcher.join();
    unsafe {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    Ok(RestrictedOutput {
        stdout,
        stderr,
        code,
    })
}

/// 后台执行受限命令：stdout/stderr 重定向到日志文件，立即返回 pid。
pub fn run_detached(
    policy: &OsSandboxPolicy,
    command_line: &str,
    cwd: Option<&Path>,
    env_pairs: &[(String, String)],
    log_path: &Path,
) -> io::Result<u32> {
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_ALWAYS, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    };
    let wide_log: Vec<u16> = log_path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let log = unsafe {
        CreateFileW(
            wide_log.as_ptr(),
            FILE_GENERIC_WRITE,
            FILE_SHARE_READ,
            &sa,
            CREATE_ALWAYS,
            0,
            std::ptr::null_mut(),
        )
    };
    if log == INVALID_HANDLE_VALUE {
        return Err(win_err("CreateFileW(log)"));
    }
    let log = OwnedHandle(log);

    let prepared = prepare(policy)?;
    let pi = spawn_restricted(
        &prepared,
        command_line,
        cwd,
        env_pairs,
        Some(log.raw()),
        Some(log.raw()),
    )?;
    let pid = pi.dwProcessId;
    unsafe {
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    Ok(pid)
}

fn wait_process(pi: &mut PROCESS_INFORMATION) -> Option<i32> {
    const INFINITE: u32 = 0xFFFF_FFFF;
    if pi.hProcess.is_null() {
        return None;
    }
    let wait = unsafe { WaitForSingleObject(pi.hProcess, INFINITE) };
    if wait == WAIT_FAILED {
        return None;
    }
    let mut code = 0u32;
    if unsafe { GetExitCodeProcess(pi.hProcess, &mut code) } == 0 {
        return None;
    }
    Some(code as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_low_sets_mandatory_label_on_temp_file() {
        // 纯功能烟囱：打标不报错即可（行为断言在集成测试覆盖）
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("labeled.txt");
        std::fs::write(&file, "x").unwrap();
        label_low(&file).expect("label");
    }
}

#[cfg(test)]
mod behavior_tests {
    use super::*;

    fn env_pairs() -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| {
                matches!(
                    k.as_str(),
                    "PATH" | "TEMP" | "TMP" | "SYSTEMROOT" | "SYSTEMDRIVE" | "WINDIR"
                )
            })
            .collect();
        v.sort();
        v
    }

    /// 真实语义（Windows 固有行为，模块头文档已注明）：
    /// - 既有 Medium 文件受 No-Write-Up 保护（改写/追加/删除均拒）；
    /// - 新建文件继承创建者 IL=Low，可落地（带 Low 标签，可归因）。
    ///
    /// 因此"拒写"断言统一用"追加父进程预建的既有文件"。

    #[test]
    fn read_only_blocks_writes_to_existing_files() {
        let policy = OsSandboxPolicy {
            mode: OsSandboxMode::ReadOnly,
            workspace_root: std::env::temp_dir(),
            extra_writable: vec![],
        };
        let env = env_pairs();

        // 执行能力正常（stdout 管道可用）
        let out = run_capture(&policy, "cmd /c echo probe-ok", None, &env).expect("spawn");
        assert_eq!(
            out.code,
            Some(0),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stdout.starts_with(b"probe-ok"),
            "stdout={:?}",
            out.stdout
        );

        // 既有文件（父进程 Medium 预建）不可追加。必须用全新目录：
        // 早期运行可能留下 Low 子进程创建的文件（标签 Low、覆写内容不重置），
        // 会把"拒写"用例污染成"可写"
        let fresh = tempfile::tempdir().unwrap();
        let medium = fresh.path().join("medium-file.txt");
        std::fs::write(
            &medium, "parent
",
        )
        .unwrap();
        let out = run_capture(
            &policy,
            &format!("cmd /c echo append >> \"{}\"", medium.display()),
            None,
            &env,
        )
        .expect("spawn");
        assert_ne!(
            out.code,
            Some(0),
            "append to existing Medium file must be denied"
        );
        assert_eq!(
            std::fs::read_to_string(&medium).unwrap(),
            "parent
"
        );
    }

    #[test]
    fn workspace_write_allows_labeled_roots_denies_existing_elsewhere() {
        let ws = tempfile::tempdir().unwrap();
        // "工作区外"必须放在 %TEMP% 之外：workspace_write 会递归标注整个
        // %TEMP%（bash 子进程依赖临时目录），TEMP 下的目录都属授权范围
        let outside_base = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let outside = tempfile::Builder::new()
            .prefix("dt-os-sandbox-outside-")
            .tempdir_in(&outside_base)
            .expect("scratch dir outside TEMP");
        std::fs::create_dir_all(ws.path().join(".git")).unwrap();
        std::fs::write(
            ws.path().join(".git/config"),
            "gitcfg
",
        )
        .unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(
            ws.path().join("src/existing.txt"),
            "old
",
        )
        .unwrap();
        std::fs::write(
            outside.path().join("existing.txt"),
            "keep
",
        )
        .unwrap();

        let policy = OsSandboxPolicy {
            mode: OsSandboxMode::WorkspaceWrite,
            workspace_root: ws.path().to_path_buf(),
            extra_writable: vec![],
        };
        let env = env_pairs();

        // 已标注根内：既有文件可改（src 打了 Low 标签）
        let out = run_capture(
            &policy,
            &format!(
                "cmd /c echo new >> \"{}\"",
                ws.path().join("src/existing.txt").display()
            ),
            None,
            &env,
        )
        .expect("spawn");
        assert_eq!(
            out.code,
            Some(0),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(std::fs::read_to_string(ws.path().join("src/existing.txt"))
            .unwrap()
            .contains("new"));

        // 已标注根内：新建文件可落地（继承 Low 标签）
        let new_file = ws.path().join("src/created.txt");
        let out = run_capture(
            &policy,
            &format!("cmd /c echo made > \"{}\"", new_file.display()),
            None,
            &env,
        )
        .expect("spawn");
        assert_eq!(out.code, Some(0));
        assert!(new_file.exists());

        // 工作区外既有文件：拒
        let out = run_capture(
            &policy,
            &format!(
                "cmd /c echo bad >> \"{}\"",
                outside.path().join("existing.txt").display()
            ),
            None,
            &env,
        )
        .expect("spawn");
        assert_ne!(out.code, Some(0), "append outside must be denied");
        assert_eq!(
            std::fs::read_to_string(outside.path().join("existing.txt")).unwrap(),
            "keep
"
        );

        // .git（未打标）既有文件：拒
        let out = run_capture(
            &policy,
            &format!(
                "cmd /c echo bad >> \"{}\"",
                ws.path().join(".git/config").display()
            ),
            None,
            &env,
        )
        .expect("spawn");
        assert_ne!(out.code, Some(0), "append into .git must be denied");
        assert_eq!(
            std::fs::read_to_string(ws.path().join(".git/config")).unwrap(),
            "gitcfg
"
        );
    }
}
