//! 登录自启（opt-in）：把一条命令登记到**当前用户**的会话启动项。
//!
//! 平台矩阵缺口 G1；batch7 RFC §D6-1 与 §D7「自启（opt-in）」：
//!
//! - **不是服务**。Windows 走 HKCU 的 Run 键、macOS 走 LaunchAgent、Linux 走 XDG
//!   autostart，都在用户会话内生效——不引 SYSTEM、不需要管理员权限（D7 明确
//!   排除 Windows 服务与常驻 launchd）。
//! - **默认不登记**，只有显式 [`enable`] 才写入（D6-1：默认不自启）。
//! - **登记状态以 OS 启动项为唯一事实源**，不另存配置项——两处状态必然漂移
//!   （用户在系统设置里关掉启动项之后，配置会说谎）。
//!
//! 纯逻辑（命令行 / 启动项文件的渲染、可执行文件查找与校验）与平台无关、
//! 全平台可测；平台专属的只有三类副作用：读、写、删启动项，以及（macOS）
//! 通知 launchd。副作用函数都接收显式的落点（注册表子键 / 目录），生产入口
//! 用默认落点、测试用临时落点——**单测不碰用户真实的启动项**。

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::util::{home_dir, normalize_display_path};

/// 启动项在系统「启动应用」界面里的名字（Windows Run 键的值名）。
#[cfg(any(windows, target_os = "linux", test))]
const DISPLAY_NAME: &str = "DTCode Daemon";
/// macOS LaunchAgent 的 label，也是 Linux 启动项文件名的主干。
#[cfg(any(target_os = "linux", target_os = "macos", test))]
const ENTRY_ID: &str = "com.dtcloud.codeagent.daemon";

/// 自启项要执行的命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartCommand {
    exe: PathBuf,
    args: Vec<String>,
}

impl AutostartCommand {
    /// `exe` 必须是绝对路径：登录时的工作目录与 PATH 都不可靠，登记相对路径
    /// 等于登记一个启动时才随缘解析的目标。Windows verbatim 前缀（`\\?\`）
    /// 会被剥掉——`CreateProcessW` 不认它。
    pub fn new(exe: PathBuf, args: Vec<String>) -> Result<Self, AutostartError> {
        let exe = PathBuf::from(normalize_display_path(&exe));
        if !exe.is_absolute() {
            return Err(AutostartError::RelativeExecutable(exe));
        }
        Ok(Self { exe, args })
    }

    /// daemon 的登录自启命令：`<exe> daemon start [--detach] --cwd <workspace>`。
    ///
    /// 工作区总是显式带上：启动器拉起进程时的工作目录不可控（Windows Run 键
    /// 是 system32 或主目录、launchd 是 `/`），而 daemon 的工作区就是它服务的
    /// 会话的沙箱根。`--detach` 是否带上随平台而异（见各平台模块的
    /// `DAEMON_ARGS`）：Windows / Linux 用 `--detach`（不占终端、输出进
    /// daemon.log）；macOS 由 launchd 托管，必须前台运行。
    pub fn daemon(exe: PathBuf, workspace: PathBuf) -> Result<Self, AutostartError> {
        let workspace = PathBuf::from(normalize_display_path(&workspace));
        if !workspace.is_absolute() {
            return Err(AutostartError::RelativeWorkspace(workspace));
        }
        let mut args = vec!["daemon".to_string(), "start".to_string()];
        args.extend(platform::DAEMON_ARGS.iter().map(ToString::to_string));
        args.extend([
            "--cwd".to_string(),
            workspace.to_string_lossy().into_owned(),
        ]);
        Self::new(exe, args)
    }

    /// 在 PATH（原生值，显式传入便于测试）上找到可执行文件，构造 daemon 自启
    /// 命令。桌面应用自身不是 CLI——它登记的必须是 PATH 上的 `dtcode`。
    pub fn daemon_from_path(path_env: &OsStr, workspace: PathBuf) -> Result<Self, AutostartError> {
        let exe = find_on_path("dtcode", path_env).ok_or(AutostartError::NotFoundOnPath)?;
        Self::daemon(exe, workspace)
    }

    pub fn exe(&self) -> &Path {
        &self.exe
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }
}

impl fmt::Display for AutostartCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&normalize_display_path(&self.exe))?;
        for arg in &self.args {
            f.write_str(" ")?;
            f.write_str(arg)?;
        }
        Ok(())
    }
}

/// 登记状态（以 OS 启动项为准）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartState {
    Enabled,
    Disabled,
}

impl AutostartState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    #[error("autostart needs an absolute executable path, got {}", .0.display())]
    RelativeExecutable(PathBuf),
    #[error("the daemon workspace must be an absolute path, got {}", .0.display())]
    RelativeWorkspace(PathBuf),
    #[error("workspace {}: {reason}", .0.display(), reason = .1)]
    UnusableWorkspace(PathBuf, String),
    #[error(
        "refusing workspace {path}: the daemon workspace doubles as the session sandbox \
         root and cannot be a filesystem root",
        path = .0.display()
    )]
    WorkspaceIsRoot(PathBuf),
    #[error(
        "refusing workspace {path}: the daemon workspace doubles as the session sandbox \
         root and must not be your home directory; pass a project directory instead",
        path = .0.display()
    )]
    WorkspaceIsHome(PathBuf),
    #[error(
        "the dtcode executable was not found on PATH; install the dtcode CLI, or run \
         `dtcode daemon autostart enable` from it"
    )]
    NotFoundOnPath,
    #[error("daemon autostart is not supported on this platform")]
    UnsupportedPlatform,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// 把用户给出的目录校验成可登记的 daemon 工作区，返回规范化后的绝对路径。
///
/// daemon 是单工作区的：它的工作区就是它所服务的会话的沙箱根。所以——
/// - 必须是已存在的目录；
/// - 不能是文件系统根（以根为工作区等于让 workspace-write 覆盖整盘）；
/// - 不能是用户主目录：终端默认就落在主目录，以它为工作区几乎总是手滑。
///
/// CLI 的 `daemon start --cwd` / `daemon autostart enable` 与 Desktop 的登录自启
/// 开关共用这一条规则。
pub fn daemon_workspace(dir: &Path) -> Result<PathBuf, AutostartError> {
    let canonical = dir
        .canonicalize()
        .map_err(|e| AutostartError::UnusableWorkspace(dir.to_path_buf(), e.to_string()))?;
    if !canonical.is_dir() {
        return Err(AutostartError::UnusableWorkspace(
            dir.to_path_buf(),
            "not a directory".to_string(),
        ));
    }
    if canonical.parent().is_none() {
        return Err(AutostartError::WorkspaceIsRoot(canonical));
    }
    // canonicalize 在 Windows 上带 \? 前缀：之后 set_current_dir 会让进程里
    // 读到的 cwd 全带上它，登记进启动项也不好看——先剥掉。
    let canonical = PathBuf::from(normalize_display_path(&canonical));
    let is_home = home_dir()
        .and_then(|home| home.canonicalize().ok())
        .map(|home| Path::new(&normalize_display_path(&home)) == Path::new(&canonical))
        .unwrap_or(false);
    if is_home {
        return Err(AutostartError::WorkspaceIsHome(canonical));
    }
    Ok(canonical)
}

/// 当前平台是否支持登录自启（Windows / macOS / Linux）。
#[must_use]
pub fn supported() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

/// 当前用户的 daemon 登录自启是否已登记。
pub fn state() -> Result<AutostartState, AutostartError> {
    let location = platform::default_location()?;
    Ok(platform::state_at(&location)?)
}

/// 登记 `cmd` 为登录自启（幂等：重复登记会覆盖成当前命令——CLI 被移动或重装
/// 后再执行一次即可修正）。**只登记，不启动**：是否现在启动是用户的决定。
pub fn enable(cmd: &AutostartCommand) -> Result<(), AutostartError> {
    let location = platform::default_location()?;
    platform::enable_at(&location, cmd)?;
    Ok(())
}

/// 取消登记（幂等；不影响正在运行的 daemon）。
pub fn disable() -> Result<(), AutostartError> {
    let location = platform::default_location()?;
    platform::disable_at(&location)?;
    Ok(())
}

// ── 派生后台进程 ────────────────────────────────────────────────

/// 把 `command` 配置成「脱离当前终端 / 控制台」的后台进程形态。登录自启的
/// 启动项、`daemon start --detach` 派生的守护进程都走这里。
///
/// - Windows：`CREATE_NO_WINDOW`（无窗口的控制台）+ `CREATE_NEW_PROCESS_GROUP`
///   （不接收父控制台的 Ctrl+C / 关闭事件——关掉启动它的终端不连坐）。并把
///   **本进程的标准句柄改成不可继承**：子进程以 `bInheritHandles = TRUE` 创建，
///   否则会把我们的 stdout / stderr 一并带走——调用方若用管道接收本进程的
///   输出（脚本、CI、桌面端），管道写端就被后台进程一直持有，调用方要等它
///   退出才读到 EOF。本进程随后即退出，改动只影响这次派生。
/// - Unix：自成进程组，不在这个终端的前台组里，终端关闭（SIGHUP）不会波及。
///
/// 调用方仍需自己设置 stdio（后台进程没有终端，输出要有去处）；
/// `kill_on_drop` 也归调用方管。
pub fn prepare_detached_spawn(command: &mut tokio::process::Command) -> io::Result<()> {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        make_std_handles_non_inheritable();
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(not(any(windows, unix)))]
    let _ = command;
    Ok(())
}

/// 把本进程的三个标准句柄改成不可继承（见 [`prepare_detached_spawn`]）。
#[cfg(windows)]
fn make_std_handles_non_inheritable() {
    use windows_sys::Win32::Foundation::{
        SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle 只读进程参数，无效时返回 NULL /
        // INVALID_HANDLE_VALUE。控制台句柄不参与句柄继承，对它调用
        // SetHandleInformation 会失败——那正是不需要处理的情况，忽略返回值。
        unsafe {
            let handle = GetStdHandle(which);
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                continue;
            }
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
        }
    }
}

// ── 平台无关的渲染与查找 ────────────────────────────────────────

/// Windows 启动项的命令行，按 `CommandLineToArgvW` 的引号规则生成：可执行文件
/// 路径一律加引号；参数仅在没有空格 / 制表 / 引号时才可裸写。
#[cfg(any(windows, test))]
fn windows_command_line(exe: &Path, args: &[String]) -> String {
    let mut out = format!("\"{}\"", exe.to_string_lossy());
    for arg in args {
        out.push(' ');
        out.push_str(&quote_windows_arg(arg));
    }
    out
}

/// MSVCRT 参数引号规则：引号前的反斜杠加倍后转义引号，结尾的反斜杠加倍后
/// 再闭合（否则 `\"` 会被吃成字面引号）。
#[cfg(any(windows, test))]
fn quote_windows_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// XDG Desktop Entry 的 `Exec` 值：每个参数做百分号编码——除 ASCII 字母数字与
/// `/ - _ . :` 之外一律编成 `%XX`（UTF-8 逐字节）。保留字符与 `%` 自身都不会
/// 裸露，不依赖各实现方对引号嵌套的解码差异。
#[cfg(any(target_os = "linux", test))]
fn desktop_exec_value(exe: &Path, args: &[String]) -> String {
    fn encode(part: &str) -> String {
        let mut out = String::with_capacity(part.len());
        for byte in part.bytes() {
            if byte.is_ascii_alphanumeric() || b"/-_.:".contains(&byte) {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }
    let mut out = encode(&exe.to_string_lossy());
    for arg in args {
        out.push(' ');
        out.push_str(&encode(arg));
    }
    out
}

/// 直接接收 `exe` / `args` 而不是 [`AutostartCommand`]：纯渲染不依赖平台相关的
/// 路径校验，测试可以用任意平台的路径形态。
#[cfg(any(target_os = "linux", test))]
fn render_desktop_entry(exe: &Path, args: &[String]) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={DISPLAY_NAME}\n\
         Comment=Start the DTCode background daemon at login\n\
         Exec={}\n\
         Terminal=false\n",
        desktop_exec_value(exe, args)
    )
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// macOS LaunchAgent 的 plist。`RunAtLoad` 让 launchd 在登录（以及 bootstrap）
/// 时拉起；不设 `KeepAlive`——daemon 崩溃后自动重启会把「默认不自启」变成
/// 「默认常驻」，要重启由用户显式 `daemon start`。
#[cfg(any(target_os = "macos", test))]
fn render_launch_agent(exe: &Path, args: &[String], log_path: &Path) -> String {
    let exe = exe.to_string_lossy();
    let program: String = std::iter::once(exe.as_ref())
        .chain(args.iter().map(String::as_str))
        .map(|part| format!("        <string>{}</string>\n", xml_escape(part)))
        .collect();
    let log_path = xml_escape(&log_path.to_string_lossy());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>Label</key>\n\
             <string>{ENTRY_ID}</string>\n\
             <key>ProgramArguments</key>\n\
             <array>\n\
         {program}\
             </array>\n\
             <key>RunAtLoad</key>\n\
             <true/>\n\
             <key>ProcessType</key>\n\
             <string>Interactive</string>\n\
             <key>StandardOutPath</key>\n\
             <string>{log_path}</string>\n\
             <key>StandardErrorPath</key>\n\
             <string>{log_path}</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// 在 `path_env`（PATH 的原生值）上查找可执行文件。Windows 只认 `<name>.exe`：
/// `.cmd` / `.bat` 垫片做启动项会拉起控制台窗口，引号规则也不同；Unix 要求
/// 普通文件且带任一可执行位。空条目（表示当前目录）跳过。
fn find_on_path(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_env)
        .filter(|dir| !dir.as_os_str().is_empty())
        .find_map(|dir| {
            let candidate = if cfg!(windows) {
                dir.join(format!("{name}.exe"))
            } else {
                dir.join(name)
            };
            let metadata = std::fs::metadata(&candidate).ok()?;
            if !metadata.is_file() {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return None;
                }
            }
            Some(candidate)
        })
}

#[cfg(windows)]
fn wide_null_terminated(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 写入 `path`：同目录临时文件 + `sync_all` + 原子 rename。临时文件用
/// `create_new` 打开（不跟随预置的符号链接）；rename 替换的是目标本身——目标若
/// 是符号链接，被换掉的是链接而不是它的指向。
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn write_new_or_replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
    {
        Ok(file) => file,
        // 上次崩溃留下的同名临时文件：清掉重来（名字含 pid，复用概率极低）。
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(&tmp)?;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?
        }
        Err(e) => return Err(e),
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    result?;
    std::fs::rename(&tmp, path)
}

// ── Windows：HKCU Run 键 ────────────────────────────────────────

#[cfg(windows)]
mod platform {
    use super::{AutostartCommand, AutostartState, DISPLAY_NAME};
    use std::io;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND};
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };

    /// Run 键登记的是控制台程序：登录时 shell 会给它开窗口，`--detach` 让父进程
    /// 派生无窗口的 daemon 后尽快退出。
    pub(super) const DAEMON_ARGS: &[&str] = &["--detach"];

    /// HKCU 下的 Run 键：仅当前用户、登录时由 shell 执行，不需要管理员权限。
    pub(super) fn default_location() -> io::Result<String> {
        Ok(r"Software\Microsoft\Windows\CurrentVersion\Run".to_string())
    }

    /// Win32 错误码 → io::Result（带上 API 名；0 即成功）。
    fn win32(api: &str, code: u32) -> io::Result<()> {
        if code == 0 {
            return Ok(());
        }
        Err(io::Error::other(format!(
            "{api} failed: {}",
            io::Error::from_raw_os_error(code as i32)
        )))
    }

    pub(super) fn enable_at(subkey: &str, cmd: &AutostartCommand) -> io::Result<()> {
        let value =
            super::wide_null_terminated(&super::windows_command_line(cmd.exe(), cmd.args()));
        let subkey = super::wide_null_terminated(subkey);
        let name = super::wide_null_terminated(DISPLAY_NAME);
        // SAFETY: 三个宽串都以 NUL 结尾并在调用期间存活；cbdata 含结尾 NUL
        // （REG_SZ 的约定），lpdata 指向 UTF-16 字节。
        let code = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        win32("RegSetKeyValueW", code)
    }

    pub(super) fn disable_at(subkey: &str) -> io::Result<()> {
        let subkey = super::wide_null_terminated(subkey);
        let name = super::wide_null_terminated(DISPLAY_NAME);
        // SAFETY: 同上；本就未登记时返回 NOT_FOUND，属幂等成功。
        let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, subkey.as_ptr(), name.as_ptr()) };
        match code {
            0 | ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND => Ok(()),
            other => win32("RegDeleteKeyValueW", other),
        }
    }

    pub(super) fn state_at(subkey: &str) -> io::Result<AutostartState> {
        let subkey = super::wide_null_terminated(subkey);
        let name = super::wide_null_terminated(DISPLAY_NAME);
        let mut kind = 0u32;
        let mut bytes = 0u32;
        // SAFETY: 同上；pvdata 为 NULL 时只回填所需大小，用来探测值是否存在。
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                &mut kind,
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        match code {
            0 => Ok(AutostartState::Enabled),
            ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND => Ok(AutostartState::Disabled),
            other => win32("RegGetValueW", other).map(|_| AutostartState::Disabled),
        }
    }
}

// ── Linux：XDG autostart ────────────────────────────────────────

#[cfg(target_os = "linux")]
mod platform {
    use super::{
        render_desktop_entry, write_new_or_replace, AutostartCommand, AutostartState, ENTRY_ID,
    };
    use crate::util::home_dir;
    use std::io;
    use std::path::{Path, PathBuf};

    /// 桌面环境登录时直接拉起本命令、没有终端；`--detach` 让输出进 daemon.log
    /// 而不是散落在会话日志里。
    pub(super) const DAEMON_ARGS: &[&str] = &["--detach"];

    fn file_name() -> String {
        format!("{ENTRY_ID}.desktop")
    }

    /// `$XDG_CONFIG_HOME/autostart`（相对路径的 XDG_CONFIG_HOME 按规范忽略），
    /// 未设置时是 `~/.config/autostart`。
    pub(super) fn default_location() -> io::Result<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home_dir().map(|home| home.join(".config")))
            .ok_or_else(|| {
                io::Error::other("neither $XDG_CONFIG_HOME nor a home directory is available")
            })?;
        Ok(base.join("autostart"))
    }

    pub(super) fn enable_at(dir: &Path, cmd: &AutostartCommand) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        write_new_or_replace(
            &dir.join(file_name()),
            render_desktop_entry(cmd.exe(), cmd.args()).as_bytes(),
        )
    }

    pub(super) fn disable_at(dir: &Path) -> io::Result<()> {
        match std::fs::remove_file(dir.join(file_name())) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()), // 本就未登记：幂等。
        }
    }

    pub(super) fn state_at(dir: &Path) -> io::Result<AutostartState> {
        Ok(if dir.join(file_name()).try_exists()? {
            AutostartState::Enabled
        } else {
            AutostartState::Disabled
        })
    }
}

// ── macOS：LaunchAgent ──────────────────────────────────────────

#[cfg(target_os = "macos")]
mod platform {
    use super::{
        render_launch_agent, write_new_or_replace, AutostartCommand, AutostartState, ENTRY_ID,
    };
    use crate::util::{dtcloud_data_dir_or_temp, home_dir};
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    /// launchd 托管进程的生命周期，daemon 必须前台运行——`--detach` 会让
    /// launchd 看到父进程立刻退出、把任务记为已结束，真正的 daemon 反而脱离托管。
    pub(super) const DAEMON_ARGS: &[&str] = &[];

    fn plist_path(dir: &Path) -> PathBuf {
        dir.join(format!("{ENTRY_ID}.plist"))
    }

    /// `~/Library/LaunchAgents`。
    pub(super) fn default_location() -> io::Result<PathBuf> {
        home_dir()
            .map(|home| home.join("Library").join("LaunchAgents"))
            .ok_or_else(|| io::Error::other("no home directory for LaunchAgents"))
    }

    fn launchctl(args: &[&str]) -> io::Result<std::process::Output> {
        std::process::Command::new("launchctl").args(args).output()
    }

    fn stderr_tail(output: &std::process::Output) -> String {
        String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(300)
            .collect()
    }

    pub(super) fn enable_at(dir: &Path, cmd: &AutostartCommand) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let log_dir = dtcloud_data_dir_or_temp();
        std::fs::create_dir_all(&log_dir)?;
        let plist = plist_path(dir);
        write_new_or_replace(
            &plist,
            render_launch_agent(cmd.exe(), cmd.args(), &log_dir.join("daemon.log")).as_bytes(),
        )?;
        let domain = format!("gui/{}", std::fs::metadata(dir)?.uid());
        // 已加载就不动它：bootout 会把正在服务的 daemon 一并停掉。未加载才
        // bootstrap（RunAtLoad 立即拉起）。
        if !launchctl(&["print", &format!("{domain}/{ENTRY_ID}")])?
            .status
            .success()
        {
            let output = launchctl(&["bootstrap", &domain, &plist.to_string_lossy()])?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "launchctl bootstrap failed: {}",
                    stderr_tail(&output)
                )));
            }
        }
        Ok(())
    }

    pub(super) fn disable_at(dir: &Path) -> io::Result<()> {
        match std::fs::remove_file(plist_path(dir)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // 已加载的服务要卸载：launchd 会向 daemon 发 SIGTERM，走 stop 的排空
        // 路径。未加载时 launchctl 报错，属预期，忽略。
        let domain = format!("gui/{}", std::fs::metadata(dir)?.uid());
        let _ = launchctl(&["bootout", &format!("{domain}/{ENTRY_ID}")]);
        Ok(())
    }

    pub(super) fn state_at(dir: &Path) -> io::Result<AutostartState> {
        Ok(if plist_path(dir).try_exists()? {
            AutostartState::Enabled
        } else {
            AutostartState::Disabled
        })
    }
}

// ── 其它平台：不支持 ────────────────────────────────────────────

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod platform {
    use super::{AutostartCommand, AutostartError, AutostartState};
    use std::io;

    pub(super) const DAEMON_ARGS: &[&str] = &[];

    fn unsupported() -> io::Error {
        io::Error::other(AutostartError::UnsupportedPlatform.to_string())
    }

    pub(super) fn default_location() -> io::Result<()> {
        Err(unsupported())
    }

    pub(super) fn enable_at(_: &(), _: &AutostartCommand) -> io::Result<()> {
        Err(unsupported())
    }

    pub(super) fn disable_at(_: &()) -> io::Result<()> {
        Err(unsupported())
    }

    pub(super) fn state_at(_: &()) -> io::Result<AutostartState> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn absolute_exe() -> &'static Path {
        if cfg!(windows) {
            Path::new(r"C:\Tools\dtcode.exe")
        } else {
            Path::new("/usr/local/bin/dtcode")
        }
    }

    fn workspace() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\work\project")
        } else {
            PathBuf::from("/work/project")
        }
    }

    #[test]
    fn daemon_command_is_absolute_and_pins_the_workspace() {
        let cmd =
            AutostartCommand::daemon(absolute_exe().to_path_buf(), workspace()).expect("absolute");
        assert_eq!(cmd.exe(), absolute_exe());
        assert_eq!(&cmd.args()[..2], ["daemon", "start"]);
        let detach: Vec<&str> = platform::DAEMON_ARGS.to_vec();
        assert_eq!(&cmd.args()[2..2 + detach.len()], detach.as_slice());
        // 工作区总是显式带上：启动器的工作目录不可控，而它就是会话的沙箱根。
        assert_eq!(
            &cmd.args()[2 + detach.len()..],
            ["--cwd", workspace().to_str().unwrap()]
        );
        assert!(supported());
    }

    #[test]
    fn relative_paths_are_rejected() {
        let err = AutostartCommand::new(PathBuf::from("dtcode"), Vec::new())
            .expect_err("relative executable must be rejected");
        assert!(matches!(err, AutostartError::RelativeExecutable(_)));
        let err = AutostartCommand::daemon(absolute_exe().to_path_buf(), PathBuf::from("project"))
            .expect_err("relative workspace must be rejected");
        assert!(matches!(err, AutostartError::RelativeWorkspace(_)));
    }

    #[cfg(windows)]
    #[test]
    fn windows_verbatim_prefix_is_stripped() {
        let cmd = AutostartCommand::daemon(
            PathBuf::from(r"\\?\C:\Tools\dtcode.exe"),
            PathBuf::from(r"\\?\C:\work\project"),
        )
        .expect("absolute");
        assert_eq!(cmd.exe(), Path::new(r"C:\Tools\dtcode.exe"));
        assert!(cmd.args().iter().any(|arg| arg == r"C:\work\project"));
    }

    #[test]
    fn windows_command_line_quotes_like_commandlinetoargvw() {
        let exe = Path::new(r"C:\Program Files\dtcode\dtcode.exe");
        assert_eq!(
            windows_command_line(exe, &["daemon".into(), "start".into()]),
            r#""C:\Program Files\dtcode\dtcode.exe" daemon start"#
        );
        // 含空格 / 引号 / 结尾反斜杠的参数按 MSVCRT 规则转义。
        assert_eq!(quote_windows_arg("plain"), "plain");
        assert_eq!(quote_windows_arg("with space"), "\"with space\"");
        assert_eq!(quote_windows_arg(r#"a"b"#), r#""a\"b""#);
        // 引号前已有的反斜杠先加倍，再加一个去转义引号。
        assert_eq!(quote_windows_arg(r#"a\"b"#), r#""a\\\"b""#);
        // 不含空格 / 制表 / 引号的参数不需要加引号，结尾反斜杠也就不用加倍。
        assert_eq!(quote_windows_arg(r"C:\dir\"), r"C:\dir\");
        // 需要加引号且以反斜杠结尾时加倍——否则 \" 会被吃成字面引号。
        assert_eq!(
            quote_windows_arg("C:\\dir with space\\"),
            "\"C:\\dir with space\\\\\""
        );
        assert_eq!(quote_windows_arg(""), "\"\"");
    }

    #[test]
    fn desktop_entry_percent_encodes_reserved_characters() {
        let exe = Path::new("/home/a b/bin/dtcode");
        assert_eq!(
            desktop_exec_value(exe, &["daemon".into(), "x&y%".into()]),
            "/home/a%20b/bin/dtcode daemon x%26y%25"
        );
        let entry = render_desktop_entry(exe, &["daemon".into()]);
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
        assert!(entry.contains("\nExec=/home/a%20b/bin/dtcode daemon\n"));
        assert!(entry.ends_with("Terminal=false\n"));
    }

    #[test]
    fn launch_agent_plist_escapes_xml_and_pins_the_label() {
        let plist = render_launch_agent(
            Path::new("/Users/a&b/dtcode"),
            &["daemon".into(), "<start>".into()],
            Path::new("/Users/a&b/.dtcloud-code/daemon.log"),
        );
        assert!(plist.contains("<string>com.dtcloud.codeagent.daemon</string>"));
        assert!(plist.contains("<string>/Users/a&amp;b/dtcode</string>"));
        assert!(plist.contains("<string>&lt;start&gt;</string>"));
        assert!(plist.contains("<string>/Users/a&amp;b/.dtcloud-code/daemon.log</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>"));
        // 不设 KeepAlive：崩溃后不自动重启（默认不自启 / 不常驻）。
        assert!(!plist.contains("KeepAlive"));
    }

    #[test]
    fn find_on_path_returns_the_first_matching_executable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = if cfg!(windows) {
            dir.path().join("dtcode.exe")
        } else {
            dir.path().join("dtcode")
        };
        std::fs::write(&file, b"").expect("fake executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
                .expect("exec bit");
        }
        // 空条目（当前目录）在前面：必须被跳过，而不是解析成一个相对路径。
        let path_env = std::env::join_paths([Path::new(""), dir.path()]).expect("join PATH");
        assert_eq!(find_on_path("dtcode", &path_env), Some(file));
        assert_eq!(find_on_path("missing", &path_env), None);
    }

    #[cfg(unix)]
    #[test]
    fn find_on_path_requires_the_executable_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("dtcode");
        std::fs::write(&file, b"").expect("fake file");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
            .expect("no exec bit");
        let path_env = std::env::join_paths([dir.path()]).expect("join PATH");
        assert_eq!(find_on_path("dtcode", &path_env), None);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn write_new_or_replace_replaces_a_symlink_instead_of_following_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "keep").expect("victim");
        let link = dir.path().join("entry");
        std::os::unix::fs::symlink(&victim, &link).expect("symlink");

        write_new_or_replace(&link, b"new").expect("write");

        assert_eq!(std::fs::read_to_string(&link).expect("entry"), "new");
        assert!(
            !link
                .symlink_metadata()
                .expect("metadata")
                .file_type()
                .is_symlink(),
            "被替换的是链接本身"
        );
        assert_eq!(std::fs::read_to_string(&victim).expect("victim"), "keep");
        assert_eq!(
            std::fs::read_dir(dir.path()).expect("dir").count(),
            2,
            "不留临时文件"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_autostart_file_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cmd =
            AutostartCommand::daemon(absolute_exe().to_path_buf(), workspace()).expect("absolute");
        assert_eq!(
            platform::state_at(dir.path()).expect("state"),
            AutostartState::Disabled
        );
        platform::disable_at(dir.path()).expect("未登记时取消也成功");

        platform::enable_at(dir.path(), &cmd).expect("enable");
        assert_eq!(
            platform::state_at(dir.path()).expect("state"),
            AutostartState::Enabled
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("com.dtcloud.codeagent.daemon.desktop"))
                .expect("desktop entry"),
            render_desktop_entry(cmd.exe(), cmd.args())
        );

        platform::disable_at(dir.path()).expect("disable");
        platform::disable_at(dir.path()).expect("重复取消幂等");
        assert_eq!(
            platform::state_at(dir.path()).expect("state"),
            AutostartState::Disabled
        );
    }

    /// 回归：经 [`prepare_detached_spawn`] 派生的孙进程不得带走本进程的标准句柄。
    ///
    /// 用三个进程复现真实调用链：本用例（调用方，用管道接收输出）→ 中间进程
    /// （运行被测代码后立刻退出）→ 长活的孙进程。修复前，中间进程的 stdout
    /// 管道写端被孙进程持有，调用方要等孙进程超时退出才读到 EOF。三个角色都由
    /// 测试二进制自身充当（靠环境变量分流）。
    #[tokio::test]
    async fn detached_grandchild_does_not_keep_the_callers_pipes_open() {
        const ROLE: &str = "DTCLOUD_TEST_DETACH_ROLE";
        const TEST_NAME: &str =
            "autostart::tests::detached_grandchild_does_not_keep_the_callers_pipes_open";
        const SLEEPER_SECS: u64 = 30;
        let role = std::env::var(ROLE).unwrap_or_default();
        let test_binary = std::env::current_exe().expect("test binary path");

        if role == "sleeper" {
            std::thread::sleep(std::time::Duration::from_secs(SLEEPER_SECS));
            return;
        }
        if role == "intermediate" {
            let mut command = tokio::process::Command::new(&test_binary);
            command
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env(ROLE, "sleeper")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(false);
            prepare_detached_spawn(&mut command).expect("prepare detached spawn");
            let child = command.spawn().expect("spawn sleeper");
            println!("sleeper={}", child.id().unwrap());
            return;
        }

        // 调用方：中间进程一退出就必须读到 EOF，而不是等孙进程。
        let intermediate = std::process::Command::new(&test_binary)
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(ROLE, "intermediate")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn intermediate");
        let intermediate_pid = intermediate.id();
        let started = std::time::Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(intermediate.wait_with_output());
        });
        let output = match rx.recv_timeout(std::time::Duration::from_secs(15)) {
            Ok(Ok(output)) => output,
            Ok(Err(e)) => panic!("intermediate failed: {e}"),
            Err(_) => {
                kill_process(intermediate_pid);
                panic!("the caller is still waiting for the intermediate's pipes");
            }
        };
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let sleeper_pid = stdout
            .lines()
            .find_map(|line| line.strip_prefix("sleeper=")?.parse::<u32>().ok());
        // 先清掉孙进程再断言：断言失败也不留下长活的进程。
        if let Some(pid) = sleeper_pid {
            kill_process(pid);
        }
        assert!(
            output.status.success(),
            "intermediate failed:\n{stdout}\n{stderr}"
        );
        assert!(
            sleeper_pid.is_some(),
            "intermediate must report the sleeper pid:\n{stdout}\n{stderr}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(SLEEPER_SECS / 2),
            "the caller waited for the sleeper — its pipes were inherited"
        );
    }

    /// 清掉孙进程。`output()` 而不是 `status()`：吞掉 taskkill 自己打印的回显，
    /// 免得混进测试输出。
    fn kill_process(pid: u32) {
        let _ = if cfg!(windows) {
            std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .output()
        } else {
            std::process::Command::new("kill")
                .args(["-9", &pid.to_string()])
                .output()
        };
    }

    /// Windows：HKCU 下**专属的临时子键**里做往返——用例结束连键一起删，
    /// 不碰真实的 Run 键。
    #[cfg(windows)]
    mod registry {
        use super::{platform, AutostartState, DISPLAY_NAME};
        use crate::autostart::{windows_command_line, AutostartCommand};
        use std::path::Path;
        use windows_sys::Win32::System::Registry::{
            RegDeleteKeyW, RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ,
        };

        struct ScratchKey(String);

        impl ScratchKey {
            fn new() -> Self {
                let nonce = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or_default();
                // 直接挂在 Software 下：删除叶子键之后不留任何中间键。
                Self(format!(
                    r"Software\dtcode-autostart-test-{}-{nonce}",
                    std::process::id()
                ))
            }
        }

        impl Drop for ScratchKey {
            fn drop(&mut self) {
                let subkey = super::super::wide_null_terminated(&self.0);
                // SAFETY: 键内此时已无值（用例末尾取消登记）；失败也只能放弃——
                // 留下的是一个空键。
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, subkey.as_ptr()) };
            }
        }

        fn read_value(subkey: &str) -> Option<String> {
            let subkey = super::super::wide_null_terminated(subkey);
            let name = super::super::wide_null_terminated(DISPLAY_NAME);
            let mut buffer = vec![0u16; 1024];
            let mut bytes = (buffer.len() * 2) as u32;
            // SAFETY: 出参指针都指向有效内存；buffer 以 NUL 结尾的宽串形式回填。
            let code = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            if code != 0 {
                return None;
            }
            let len = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
            Some(String::from_utf16_lossy(&buffer[..len]))
        }

        #[test]
        fn run_key_roundtrip_is_idempotent_and_matches_the_command_line() {
            let key = ScratchKey::new();
            let cmd = AutostartCommand::daemon(
                Path::new(r"C:\Program Files\dtcode\dtcode.exe").to_path_buf(),
                Path::new(r"C:\work\project").to_path_buf(),
            )
            .expect("absolute");

            assert_eq!(
                platform::state_at(&key.0).expect("state"),
                AutostartState::Disabled
            );
            platform::disable_at(&key.0).expect("未登记时取消也成功");

            platform::enable_at(&key.0, &cmd).expect("enable");
            assert_eq!(
                platform::state_at(&key.0).expect("state"),
                AutostartState::Enabled
            );
            assert_eq!(
                read_value(&key.0).as_deref(),
                Some(windows_command_line(cmd.exe(), cmd.args()).as_str())
            );

            // 重复登记覆盖成当前命令（CLI 被移动 / 重装、或换了工作区之后再
            // 执行一次即修正）。
            let moved = AutostartCommand::daemon(
                Path::new(r"C:\Elsewhere\dtcode.exe").to_path_buf(),
                Path::new(r"C:\work\other project").to_path_buf(),
            )
            .expect("absolute");
            platform::enable_at(&key.0, &moved).expect("re-enable");
            assert_eq!(
                read_value(&key.0).as_deref(),
                Some(windows_command_line(moved.exe(), moved.args()).as_str())
            );
            assert!(
                read_value(&key.0)
                    .unwrap_or_default()
                    .contains(r#""C:\work\other project""#),
                "带空格的工作区路径必须加引号"
            );

            platform::disable_at(&key.0).expect("disable");
            assert_eq!(
                platform::state_at(&key.0).expect("state"),
                AutostartState::Disabled
            );
        }
    }
}
