//! daemon IPC 服务端端点（Windows named pipe）的用户级访问边界。
//!
//! # 为什么需要（平台矩阵缺口复查 G3）
//!
//! `CreateNamedPipeW` 收到 NULL 安全属性时套用的**默认安全描述符**并不仅限
//! 当前用户。实测（2026-11-27，Windows 10 19045）：
//!
//! ```text
//! D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<创建者>)(A;;FR;;;WD)(A;;FR;;;AN)
//! ```
//!
//! 与官方文档一致——SYSTEM / Administrators / 创建者完全控制，**Everyone 与
//! Anonymous 只读**。只读客户端发不了请求、也读不到响应（每条连接独占一个
//! 实例），但能以只读权限**连上并占住实例**：实例上限 255，同机其他用户
//! （或匿名登录）足以把 daemon 的 IPC 饿死。此外任何提权进程都能无凭据
//! 直连 IPC 面（`/api/*`、`/daemon/stop` 在该面不设应用层鉴权）。
//!
//! # 两层边界（语义对齐 Unix 侧的目录 0700 + socket 0600）
//!
//! 1. **显式 DACL**——`D:P(A;;GA;;;<daemon 用户 SID>)`：受保护 DACL（不继承
//!    父容器的 ACE），唯一授权主体是 daemon 进程令牌的用户；
//! 2. **连接时对端 SID 校验**——accept 后经 `GetNamedPipeClientProcessId` 取
//!    客户端进程，比对其**进程主令牌**的用户 SID。DACL 检查的是连接线程的
//!    *有效*令牌：持有 SeImpersonatePrivilege 的进程可以模拟目标用户后通过
//!    第 1 层；主令牌无法靠模拟改写，第 2 层独立兜住。
//!
//! 两层任一不过即断开；取不到对端身份（进程已退出、受保护进程）同样按拒绝
//! 处理——合法客户端在等待响应期间必然存活，不存在误伤面。已知残余：PID
//! 在「连接」与「校验」之间被复用理论上可冒充，但复用方必须是本用户的
//! 进程（攻击者无法以他人身份派生进程），不构成越权。

use std::ffi::c_void;
use std::io;
use std::os::windows::io::RawHandle;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::core::PWSTR;
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetLengthSid, GetTokenInformation, IsValidSid, TokenUser, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[cfg(any(test, feature = "test-utils"))]
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;

/// named pipe 服务端端点的用户级访问边界。
pub struct PipeSecurity {
    /// DACL 的唯一授权主体。
    dacl_user: Sid,
    /// 对端进程主令牌必须匹配的用户。生产路径下与 `dacl_user` 恒相等；拆成
    /// 两个字段是为了让两层各自可测（「DACL 放行、对端不符」的路径）。
    expected_peer: Sid,
}

impl PipeSecurity {
    /// 以当前进程令牌的用户为唯一授权主体。取不到用户 SID 即失败——没有
    /// 基准 SID 就没有对端校验，调用方应拒绝以未加固的端点启动。
    pub fn current_user() -> io::Result<Self> {
        let user = current_process_user()?;
        Ok(Self {
            expected_peer: user.clone(),
            dacl_user: user,
        })
    }

    /// 测试专用：DACL 仍只授权当前用户，但对端校验基准换成 `expected_peer`
    /// （SID 字符串）——单用户的测试进程借此复现「DACL 放行、主令牌不符」。
    #[cfg(feature = "test-utils")]
    pub fn for_test_expecting_peer(expected_peer: &str) -> io::Result<Self> {
        Ok(Self {
            dacl_user: current_process_user()?,
            expected_peer: Sid::from_sid_string(expected_peer)?,
        })
    }

    /// 以显式 DACL 创建一个 pipe 服务端实例。`first` 对应首实例的
    /// `FILE_FLAG_FIRST_PIPE_INSTANCE`（创建权即单实例锁）。**每个**实例都
    /// 必须经由这里创建——直接用 `ServerOptions::create` 会回落到默认 DACL。
    pub fn create_server_instance(&self, name: &str, first: bool) -> io::Result<NamedPipeServer> {
        // P = 受保护 DACL（不继承父容器的 ACE）；GA 在内核对象上映射为 FA。
        let sddl = format!("D:P(A;;GA;;;{})", self.dacl_user.to_sid_string()?);
        let descriptor = Descriptor::from_sddl(&sddl)?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        options.first_pipe_instance(first);
        // SAFETY: attributes 在调用期间存活，lpSecurityDescriptor 指向有效的
        // 自相对描述符；CreateNamedPipeW 在调用内即拷贝描述符，返回后不再引用。
        unsafe {
            options.create_with_security_attributes_raw(
                name,
                std::ptr::addr_of_mut!(attributes).cast::<c_void>(),
            )
        }
    }

    /// 校验一条**已连接**的服务端实例：客户端进程的主令牌用户必须是授权
    /// 用户，否则返回 [`io::ErrorKind::PermissionDenied`]。
    pub fn verify_client(&self, pipe: RawHandle) -> io::Result<()> {
        verify_client_of(pipe, &self.expected_peer)
    }
}

/// 取刚失败的 Win32 调用的错误并带上 API 名。必须在失败调用之后**立即**
/// 调用——中间任何系统调用（包括句柄的 Drop）都可能改写 last-error。
fn os_error(api: &str) -> io::Error {
    let err = io::Error::last_os_error();
    io::Error::other(format!("{api} failed: {err}"))
}

/// 以 NUL 结尾的 UTF-16 串。
fn wide_null_terminated(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// SID 的自有副本。SID 是变长字节序列（长度恒为 4 的倍数），按 u32 字存储
/// 以保证 Win32 解读其内部字段时的对齐；逐位比较即 `EqualSid` 的语义。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sid(Vec<u32>);

impl Sid {
    /// 拷贝 `psid` 指向的 SID。调用方保证它指向有效 SID（`TOKEN_USER`
    /// 缓冲区内或 `ConvertStringSidToSidW` 的产物）。
    fn copy_of(psid: PSID) -> io::Result<Self> {
        // SAFETY: IsValidSid / GetLengthSid 只读 SID 头，不保留指针。
        unsafe {
            if IsValidSid(psid) == 0 {
                return Err(io::Error::other("token reported an invalid SID"));
            }
            let len = GetLengthSid(psid) as usize;
            // 有效 SID = 8 字节头 + 4×子权限数，长度恒为 4 的倍数；源指针
            // 落在系统对齐的缓冲区内，按 u32 切片读取满足对齐。
            Self::from_words(std::slice::from_raw_parts(psid.cast::<u32>(), len / 4))
        }
    }

    fn from_words(words: &[u32]) -> io::Result<Self> {
        if words.is_empty() {
            return Err(io::Error::other("empty SID"));
        }
        Ok(Self(words.to_vec()))
    }

    #[cfg(any(test, feature = "test-utils"))]
    fn from_sid_string(text: &str) -> io::Result<Self> {
        let wide = wide_null_terminated(text);
        let mut psid: PSID = std::ptr::null_mut();
        // SAFETY: wide 以 NUL 结尾；psid 为合法出参。
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut psid) } == 0 {
            return Err(os_error("ConvertStringSidToSidW"));
        }
        // SAFETY: 成功时 psid 是 LocalAlloc 的有效 SID；拷贝后释放一次。
        unsafe {
            let sid = Self::copy_of(psid);
            LocalFree(psid as HLOCAL);
            sid
        }
    }

    fn as_psid(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }

    /// 诊断用 SID 字符串；转换失败退回 `S-?`，诊断路径不再派生错误。
    fn to_string_lossy(&self) -> String {
        self.to_sid_string().unwrap_or_else(|_| "S-?".to_string())
    }

    /// `S-1-5-21-…` 形式（`ConvertSidToStringSidW` 的产物，只含数字与连字符，
    /// 可直接拼进 SDDL）。
    fn to_sid_string(&self) -> io::Result<String> {
        let mut text: PWSTR = std::ptr::null_mut();
        // SAFETY: self.0 是有效 SID 的副本（按 u32 对齐）；text 为合法出参。
        if unsafe { ConvertSidToStringSidW(self.as_psid(), &mut text) } == 0 {
            return Err(os_error("ConvertSidToStringSidW"));
        }
        // SAFETY: 成功时 text 是 LocalAlloc 的、以 NUL 结尾的宽字符串；读取后
        // 释放一次，期间不再有其它系统调用。
        unsafe {
            let string = wide_to_string(text);
            LocalFree(text as HLOCAL);
            Ok(string)
        }
    }
}

/// 以 NUL 结尾的宽字符串 → `String`（有损转换；SID/SDDL 只含 ASCII）。
///
/// # Safety
///
/// `ptr` 必须指向有效的、以 NUL 结尾的 UTF-16 串。
unsafe fn wide_to_string(ptr: PWSTR) -> String {
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

/// `ConvertStringSecurityDescriptorToSecurityDescriptorW` 的产物（LocalAlloc
/// 分配的自相对描述符），只在创建实例的调用期间存活。
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide = wide_null_terminated(sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: wide 以 NUL 结尾；descriptor 为合法出参；长度出参允许为 NULL。
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(os_error(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW",
            ));
        }
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: self.0 是 LocalAlloc 的产物，未被转移，恰在此处释放一次。
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

/// 自有的内核句柄：Drop 关闭。只在同步函数内持有，不跨 await。
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    /// `api` 用于错误文案——本函数紧跟在产生 `handle` 的调用之后执行，保证
    /// `io::Error::last_os_error` 取到的仍是该调用的错误码。
    fn new(handle: HANDLE, api: &str) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(os_error(api));
        }
        Ok(Self(handle))
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: self.0 是本类型独占的有效句柄，只在 Drop 中关闭一次。
        unsafe { CloseHandle(self.0) };
    }
}

/// 当前进程主令牌的用户 SID。`GetCurrentProcess` 返回伪句柄，无需关闭。
fn current_process_user() -> io::Result<Sid> {
    // SAFETY: token 为合法出参指针；GetCurrentProcess 不会失败。
    query_token_user(|token_out| unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, token_out)
    })
}

/// 进程 `pid` 主令牌的用户 SID。只申请 `PROCESS_QUERY_LIMITED_INFORMATION`：
/// 它不受完整性级别约束——非提权的 daemon 也查得了提权客户端（同一用户
/// 「以管理员身份运行」的终端）；换 `PROCESS_QUERY_INFORMATION` 会被高层拒绝。
fn process_user_sid(pid: u32) -> io::Result<Sid> {
    // SAFETY: OpenProcess 对任意 PID 调用安全；失败返回 NULL，句柄不继承。
    let process = OwnedHandle::new(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) },
        "OpenProcess",
    )?;
    // SAFETY: process 是有效的进程句柄；token 为合法出参指针。
    query_token_user(|token_out| unsafe { OpenProcessToken(process.raw(), TOKEN_QUERY, token_out) })
}

/// 打开一个令牌并取其用户 SID；`open` 负责写入令牌句柄（失败返回 0）。
fn query_token_user(open: impl FnOnce(*mut HANDLE) -> i32) -> io::Result<Sid> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: token 是栈上合法的出参指针。
    if open(std::ptr::addr_of_mut!(token)) == 0 {
        return Err(os_error("OpenProcessToken"));
    }
    let token = OwnedHandle::new(token, "OpenProcessToken")?;
    let mut needed = 0u32;
    // SAFETY: token 有效；长度 0 的探测调用必然失败并回填所需长度，故不查返回值。
    unsafe { GetTokenInformation(token.raw(), TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::other(
            "GetTokenInformation(TokenUser) reported a zero-length buffer",
        ));
    }
    // TOKEN_USER 与它指向的 SID 都落在这块缓冲区里：按 u64 对齐分配，Win32
    // 解引用结构体字段时满足对齐要求。
    let mut buffer = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
    // SAFETY: 缓冲区不小于所需长度；成功时内容是完整的 TOKEN_USER。
    if unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(os_error("GetTokenInformation"));
    }
    // SAFETY: 调用成功 ⇒ 缓冲区起点是一个完整的 TOKEN_USER，其 User.Sid 指向
    // 缓冲区内的有效 SID。
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    Sid::copy_of(user.User.Sid)
}

/// 校验一条已连接的服务端实例：客户端进程的主令牌用户必须等于 `expected`。
fn verify_client_of(pipe: RawHandle, expected: &Sid) -> io::Result<()> {
    let mut pid = 0u32;
    // SAFETY: pipe 是 CreateNamedPipeW 返回的服务端句柄（调用方保证），pid 为
    // 合法出参。
    if unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) } == 0 {
        return Err(os_error("GetNamedPipeClientProcessId"));
    }
    let peer = process_user_sid(pid)?;
    if peer != *expected {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "client process {pid} runs as {}, endpoint owner is {}",
                peer.to_string_lossy(),
                expected.to_string_lossy()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::ClientOptions;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    /// 进程内并行用例各自独占的 pipe 名。
    fn test_pipe_name(tag: &str) -> String {
        format!(
            r"\\.\pipe\dtcode-ipc-security-test-{tag}-{}",
            std::process::id()
        )
    }

    /// pipe 句柄实际生效的 DACL（SDDL 文本）。
    fn dacl_sddl(pipe: RawHandle) -> String {
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: pipe 是有效句柄；只取 DACL，其余出参允许为 NULL。
        let rc = unsafe {
            GetSecurityInfo(
                pipe,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(rc, 0, "GetSecurityInfo");
        let mut text: PWSTR = std::ptr::null_mut();
        // SAFETY: descriptor 是 GetSecurityInfo 的有效产物；长度出参允许为 NULL。
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                std::ptr::null_mut(),
            )
        };
        // SAFETY: descriptor 是 LocalAlloc 的产物，恰在此处释放一次。
        unsafe { LocalFree(descriptor as HLOCAL) };
        assert_ne!(
            ok, 0,
            "ConvertSecurityDescriptorToStringSecurityDescriptorW"
        );
        // SAFETY: 成功时 text 是 LocalAlloc 的、以 NUL 结尾的宽字符串；读取后
        // 释放一次。
        unsafe {
            let sddl = wide_to_string(text);
            LocalFree(text as HLOCAL);
            sddl
        }
    }

    /// 建服务端实例 + 本进程客户端连接，返回已连接的服务端句柄（客户端
    /// 句柄随返回值一起存活，避免连接被回收）。
    async fn connected_server(
        security: &PipeSecurity,
        tag: &str,
    ) -> (
        NamedPipeServer,
        tokio::net::windows::named_pipe::NamedPipeClient,
    ) {
        let name = test_pipe_name(tag);
        let server = security
            .create_server_instance(&name, true)
            .expect("server instance");
        // DACL 只授权当前用户：本测试进程连得上，本身就是第 1 层的正向验证。
        let client = ClientOptions::new()
            .open(&name)
            .expect("same-user client connects");
        server.connect().await.expect("server side connect");
        (server, client)
    }

    /// G3 第 1 层：实例的 DACL 必须是「受保护 + 仅 daemon 用户」一条 ACE——
    /// 没有 WD/AN（默认 DACL 的只读放行）、没有 BA/SY。首实例与补位实例
    /// 都要带（accept 补位的实例若走 `ServerOptions::create` 会回落默认 DACL）。
    #[tokio::test]
    async fn every_instance_carries_the_explicit_user_only_dacl() {
        let security = PipeSecurity::current_user().expect("current user");
        let name = test_pipe_name("dacl");
        let first = security
            .create_server_instance(&name, true)
            .expect("first instance");
        let next = security
            .create_server_instance(&name, false)
            .expect("next instance");

        let expected = format!(
            "D:P(A;;FA;;;{})",
            security.dacl_user.to_sid_string().expect("SID string")
        );
        assert_eq!(dacl_sddl(first.as_raw_handle()), expected);
        assert_eq!(dacl_sddl(next.as_raw_handle()), expected);
    }

    /// G3 第 2 层正向：同用户客户端（本测试进程）通过校验。
    #[tokio::test]
    async fn verify_client_accepts_a_same_user_client() {
        let security = PipeSecurity::current_user().expect("current user");
        let (server, _client) = connected_server(&security, "peer-ok").await;
        security
            .verify_client(server.as_raw_handle())
            .expect("same-user peer is accepted");
    }

    /// G3 第 2 层反向：客户端主令牌与基准不符 ⇒ PermissionDenied，且文案带
    /// PID 与两侧 SID（诊断信息）。DACL 已放行（实例连得上），拒绝完全来自
    /// 主令牌比对——这正是模拟令牌连接会被拦下的路径。
    #[tokio::test]
    async fn verify_client_rejects_a_peer_whose_primary_token_differs() {
        let security = PipeSecurity::current_user().expect("current user");
        let (server, _client) = connected_server(&security, "peer-foreign").await;
        let err = verify_client_of(
            server.as_raw_handle(),
            &Sid::from_sid_string("S-1-5-18").expect("SYSTEM SID"),
        )
        .expect_err("foreign SID must be rejected");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let message = err.to_string();
        assert!(
            message.contains(&std::process::id().to_string()),
            "文案含客户端 PID：{message}"
        );
        assert!(message.contains("S-1-5-18"), "文案含对端 SID：{message}");
        assert!(
            message.contains(&security.expected_peer.to_string_lossy()),
            "文案含 daemon 用户 SID：{message}"
        );
    }

    /// fail-closed：验不出对端身份（无效句柄、不存在的进程）只能得到 Err，
    /// 绝不因「查不到」而放行。
    #[test]
    fn verify_client_fails_closed_when_the_peer_cannot_be_identified() {
        let expected = Sid::from_sid_string("S-1-5-18").expect("SYSTEM SID");
        assert!(verify_client_of(std::ptr::null_mut(), &expected).is_err());
        assert!(process_user_sid(u32::MAX).is_err());
    }

    #[test]
    fn sid_copies_are_compared_by_value_and_print_as_sid_strings() {
        let mine = current_process_user().expect("current user SID");
        assert_eq!(mine, current_process_user().expect("stable across calls"));
        assert_ne!(mine, Sid::from_sid_string("S-1-5-18").expect("SYSTEM SID"));
        let text = mine.to_sid_string().expect("SID string");
        assert!(text.starts_with("S-1-"), "SID 字符串形态：{text}");
        assert_eq!(
            Sid::from_sid_string(&text).expect("roundtrip"),
            mine,
            "字符串形态可无损还原"
        );
        assert!(Sid::from_sid_string("not-a-sid").is_err());
        assert_eq!(mine.to_string_lossy(), text);
    }
}
