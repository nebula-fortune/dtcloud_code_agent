//! 传统 conhost 探针：在一个隐藏的真实控制台里启动交互式程序，用
//! `WriteConsoleInputW` 注入与键盘驱动相同形态的按键记录，用
//! `ReadConsoleOutputW` 读取真实屏幕。脚本格式与输出和 `tui-probe` 一致。
//!
//! Windows 10 从 cmd / PowerShell 窗口启动 dtcode 时，进程挂在这种传统控制台
//! 上——按键记录由键盘驱动直接产生，与 ConPTY「VT 序列 → conhost 合成」是
//! 两条不同的输入路径（同一个 Ctrl+/ 在两条路径上到达的形态就不同）。
//! 不弹出可见窗口，不碰用户正在用的终端。
//!
//! 仅 Windows；其它平台上直接报告不支持。

#[cfg(windows)]
mod windows {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};
    use tui_smoke_probe::{
        cli_args, control_code, env_overrides, fold_doubled_wide, number, parse_script, required,
        wait_condition, write_pid_file, Key, Step,
    };
    use winapi::shared::minwindef::{BOOL, DWORD};
    use winapi::um::errhandlingapi::GetLastError;
    use winapi::um::fileapi::{CreateFileW, OPEN_EXISTING};
    use winapi::um::handleapi::{CloseHandle, INVALID_HANDLE_VALUE};
    use winapi::um::minwinbase::{LPSECURITY_ATTRIBUTES, STILL_ACTIVE};
    use winapi::um::processthreadsapi::{
        CreateProcessW, GetExitCodeProcess, TerminateProcess, PROCESS_INFORMATION, STARTUPINFOW,
    };
    use winapi::um::winbase::{
        CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, STARTF_USESHOWWINDOW,
    };
    use winapi::um::wincon::{
        AttachConsole, FreeConsole, GetConsoleScreenBufferInfo, ReadConsoleOutputW,
        WriteConsoleInputW, CONSOLE_SCREEN_BUFFER_INFO,
    };
    use winapi::um::wincontypes::{CHAR_INFO, COORD, INPUT_RECORD, KEY_EVENT, LEFT_CTRL_PRESSED};
    use winapi::um::winnt::{
        FILE_SHARE_READ, FILE_SHARE_WRITE, GENERIC_READ, GENERIC_WRITE, HANDLE,
    };
    use winapi::um::winuser::{
        SW_HIDE, VK_BACK, VK_DOWN, VK_ESCAPE, VK_OEM_2, VK_RETURN, VK_TAB, VK_UP,
    };

    /// 附上控制台后打开的 CONOUT$ / CONIN$ 句柄（0 = 未打开）。
    static OUTPUT: AtomicUsize = AtomicUsize::new(0);
    static INPUT: AtomicUsize = AtomicUsize::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 可打印字符对应的虚拟键码。字母必须是**大写** ASCII 码——小写字母的码
    /// 落在 0x70..=0x87，那是 F1..F24 的虚拟键码，会被当成功能键。
    fn virtual_key_of(ch: char) -> u16 {
        match ch {
            'a'..='z' => ch.to_ascii_uppercase() as u16,
            'A'..='Z' | '0'..='9' => ch as u16,
            ' ' => 0x20,
            '/' => VK_OEM_2 as u16,
            _ => 0,
        }
    }

    /// 一个按键的记录参数：(虚拟键码, 字符位, 是否带 Ctrl)。
    fn key_params(key: &Key) -> (u16, u16, bool) {
        match key {
            Key::Char(c) => (
                virtual_key_of(*c),
                u16::try_from(*c as u32).unwrap_or(0),
                false,
            ),
            Key::Enter => (VK_RETURN as u16, u16::from(b'\r'), false),
            Key::Tab => (VK_TAB as u16, u16::from(b'\t'), false),
            Key::Esc => (VK_ESCAPE as u16, 0x1b, false),
            Key::Backspace => (VK_BACK as u16, 0x08, false),
            Key::Ctrl(c) => (virtual_key_of(*c), u16::from(control_code(*c)), true),
            Key::Up => (VK_UP as u16, 0, false),
            Key::Down => (VK_DOWN as u16, 0, false),
        }
    }

    fn send_keys(keys: &[Key]) {
        let handle = INPUT.load(Ordering::SeqCst) as HANDLE;
        if handle.is_null() {
            return;
        }
        let mut records: Vec<INPUT_RECORD> = Vec::with_capacity(keys.len() * 2);
        for key in keys {
            let (vk, ch, ctrl) = key_params(key);
            // 一次物理按键 = 按下 + 松开两条记录。
            for down in [1 as BOOL, 0 as BOOL] {
                let mut record: INPUT_RECORD = unsafe { std::mem::zeroed() };
                record.EventType = KEY_EVENT;
                let event = unsafe { record.Event.KeyEvent_mut() };
                event.bKeyDown = down;
                event.wRepeatCount = 1;
                event.wVirtualKeyCode = vk;
                event.wVirtualScanCode = 0;
                unsafe {
                    *event.uChar.UnicodeChar_mut() = ch;
                }
                event.dwControlKeyState = if ctrl { LEFT_CTRL_PRESSED } else { 0 };
                records.push(record);
            }
        }
        let mut written: DWORD = 0;
        let ok = unsafe {
            WriteConsoleInputW(handle, records.as_ptr(), records.len() as u32, &mut written)
        };
        if ok == 0 {
            eprintln!("conhost-probe: WriteConsoleInputW failed: {}", unsafe {
                GetLastError()
            });
        }
    }

    /// 读窗口实际显示的那一块（缓冲区可能比窗口大、窗口可能滚动过），并把
    /// 成对的宽字符折半。
    fn screen() -> Vec<String> {
        let handle = OUTPUT.load(Ordering::SeqCst) as HANDLE;
        if handle.is_null() {
            return vec!["<no console output handle>".to_string()];
        }
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = unsafe { std::mem::zeroed() };
        if unsafe { GetConsoleScreenBufferInfo(handle, &mut info) } == 0 {
            return vec![format!("<GetConsoleScreenBufferInfo failed: {}>", unsafe {
                GetLastError()
            })];
        }
        let rect = info.srWindow;
        let width = (rect.Right - rect.Left + 1).max(1) as usize;
        let height = (rect.Bottom - rect.Top + 1).max(1) as usize;
        let mut buffer: Vec<CHAR_INFO> = vec![unsafe { std::mem::zeroed() }; width * height];
        let mut read_rect = rect;
        let ok = unsafe {
            ReadConsoleOutputW(
                handle,
                buffer.as_mut_ptr(),
                COORD {
                    X: width as i16,
                    Y: height as i16,
                },
                COORD { X: 0, Y: 0 },
                &mut read_rect,
            )
        };
        if ok == 0 {
            return vec![format!("<ReadConsoleOutputW failed: {}>", unsafe {
                GetLastError()
            })];
        }
        (0..height)
            .map(|row| {
                let line: String = (0..width)
                    .map(|col| {
                        let u = unsafe { buffer[row * width + col].Char.UnicodeChar() };
                        char::from_u32(u32::from(*u)).unwrap_or('\u{fffd}')
                    })
                    .collect();
                fold_doubled_wide(line.trim_end())
            })
            .collect()
    }

    /// 末尾的空行不打印；整屏皆空时只打等待结果（同 tui-probe）。
    fn print_block(label: &str, wait: &str, lines: &[String]) {
        println!("===== {label} =====");
        println!("{wait}");
        if let Some(last) = lines.iter().rposition(|l| !l.is_empty()) {
            for line in &lines[..=last] {
                println!("{line}");
            }
        }
        println!();
    }

    fn wait_for(needle: &str, timeout_ms: u64) -> (String, Vec<String>) {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let lines = screen();
            if wait_condition(&lines, needle) {
                thread::sleep(Duration::from_millis(300));
                return ("[until ok]".to_string(), screen());
            }
            if Instant::now() >= deadline {
                return (format!("[until TIMEOUT wanted {needle:?}]"), lines);
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// 把环境变量写成 CreateProcessW 需要的 Unicode 环境块（按名覆盖，其余继承）。
    fn environment_block(overrides: &[(String, String)]) -> Vec<u16> {
        let mut entries: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| {
                !overrides
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(k))
            })
            .collect();
        entries.extend_from_slice(overrides);
        let mut block: Vec<u16> = Vec::new();
        for (k, v) in entries {
            block.extend(format!("{k}={v}\0").encode_utf16());
        }
        block.push(0);
        block
    }

    pub fn run() -> Result<(), String> {
        let args = cli_args();
        let exe = required(&args, "exe").to_string();
        let cwd = required(&args, "cwd").to_string();
        let home = required(&args, "home").to_string();
        let script_path = required(&args, "script").to_string();
        let settle_ms = number(&args, "settle-ms", 1500);
        let until_timeout = number(&args, "until-timeout-ms", 30_000);
        let startup_until = args
            .get("startup-until")
            .and_then(Option::as_deref)
            .filter(|v| !v.is_empty())
            .unwrap_or("READY");
        let script = std::fs::read_to_string(&script_path)
            .map_err(|e| format!("read {script_path}: {e}"))?;
        let steps: Vec<Step> = parse_script(&script);
        let mut overrides = vec![
            ("HOME".to_string(), home.clone()),
            ("USERPROFILE".to_string(), home.clone()),
            (
                "DTCLOUD_CODE_HOME".to_string(),
                format!("{home}\\.dtcloud-code"),
            ),
        ];
        overrides.extend(env_overrides(&args));

        // SAFETY: 下面每一段只调用控制台 / 进程 API，参数都来自已校验的局部值。
        unsafe {
            // 脱离当前控制台（若有），才能附到子进程的新控制台上。
            FreeConsole();
            let mut command = wide(&exe);
            let env = environment_block(&overrides);
            let cwd_wide = wide(&cwd);
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            startup.cb = u32::try_from(std::mem::size_of::<STARTUPINFOW>()).unwrap_or(0);
            // 隐藏窗口：不在用户桌面上弹出任何东西。
            startup.dwFlags = STARTF_USESHOWWINDOW;
            startup.wShowWindow = SW_HIDE as u16;
            let mut process: PROCESS_INFORMATION = std::mem::zeroed();
            if CreateProcessW(
                std::ptr::null(),
                command.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
                env.as_ptr() as *mut winapi::ctypes::c_void,
                cwd_wide.as_ptr(),
                &mut startup,
                &mut process,
            ) == 0
            {
                return Err(format!("CreateProcessW failed: {}", GetLastError()));
            }
            write_pid_file(&args, process.dwProcessId);

            // 子进程的控制台不一定立刻就绪：短间隔重试。
            let mut attached = 0;
            for _ in 0..20 {
                attached = AttachConsole(process.dwProcessId);
                if attached != 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(150));
            }
            if attached == 0 {
                let error = GetLastError();
                TerminateProcess(process.hProcess, 1);
                return Err(format!("AttachConsole failed: {error}"));
            }
            // 附上控制台后标准句柄不会自动更新：直接打开 CONOUT$ / CONIN$。
            // 不动这个控制台的代码页与模式：子进程（crossterm）自己管理。
            let open = |name: &str, access: u32| -> HANDLE {
                let name_wide = wide(name);
                CreateFileW(
                    name_wide.as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut() as LPSECURITY_ATTRIBUTES,
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            let output = open("CONOUT$", GENERIC_READ | GENERIC_WRITE);
            let input = open("CONIN$", GENERIC_READ | GENERIC_WRITE);
            if output == INVALID_HANDLE_VALUE || input == INVALID_HANDLE_VALUE {
                let error = GetLastError();
                TerminateProcess(process.hProcess, 1);
                FreeConsole();
                return Err(format!("opening CONIN$/CONOUT$ failed: {error}"));
            }
            OUTPUT.store(output as usize, Ordering::SeqCst);
            INPUT.store(input as usize, Ordering::SeqCst);

            let (wait, lines) = wait_for(startup_until, until_timeout);
            print_block("startup", &wait, &lines);
            for (index, step) in steps.iter().enumerate() {
                thread::sleep(Duration::from_millis(step.wait_ms));
                send_keys(&step.keys);
                let (wait, lines) = match &step.until {
                    Some(needle) => wait_for(needle, until_timeout),
                    None => {
                        thread::sleep(Duration::from_millis(settle_ms));
                        (format!("[settled {settle_ms}ms]"), screen())
                    }
                };
                print_block(&format!("step {} {}", index + 1, step.label), &wait, &lines);
            }

            let mut exit_code: DWORD = 0;
            let running = GetExitCodeProcess(process.hProcess, &mut exit_code) != 0
                && exit_code == STILL_ACTIVE as DWORD;
            if running {
                println!("child still running → killed");
                TerminateProcess(process.hProcess, 1);
            } else {
                println!("child exited: {exit_code}");
            }
            let _ = std::io::stdout().flush();
            CloseHandle(output);
            CloseHandle(input);
            CloseHandle(process.hThread);
            CloseHandle(process.hProcess);
            FreeConsole();
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        match windows::run() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("conhost-probe: {e}");
                std::process::exit(2)
            }
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("conhost-probe: only supported on Windows");
        std::process::exit(2)
    }
}
