//! ConPTY 探针：在伪终端里启动一个交互式程序（dtcode 的 TUI），按脚本注入
//! 按键、等到目标文本出现，再把屏幕原文打印出来。
//!
//! Windows Terminal、VS Code 集成终端走的也是「按键 → VT 序列 → ConPTY 合成
//! 输入记录」这条路，所以这里的按键注入对那条路径有代表性；物理终端窗口里
//! 的手工敲击仍然替代不了。
//!
//! 用法见 README；输出格式见 [`tui_smoke_probe`] 的文档与 [`print_block`]。

use portable_pty::{CommandBuilder, NativePtySystem, PtySize, PtySystem};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tui_smoke_probe::{
    cli_args, env_overrides, number, parse_script, required, wait_condition, write_pid_file, Step,
};

type Parser = Arc<Mutex<vt100::Parser>>;

/// 读线程：把伪终端的输出喂给 vt100，并应答 conhost 的终端查询。
///
/// portable-pty 创建伪终端时带了 `PSEUDOCONSOLE_INHERIT_CURSOR`：conhost 启动
/// 时先发 `\x1b[6n`（查询光标位置）并**等回应**，没人应答子进程就一直卡在
/// 启动——现象是只读到 4 个字节。
fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    parser: Parser,
) {
    thread::spawn(move || {
        let mut tail: Vec<u8> = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let _ = parser.lock().map(|mut p| p.write(&buf[..n]));
                    tail.extend_from_slice(&buf[..n]);
                    let keep = tail.len().saturating_sub(32);
                    tail.drain(..keep);
                    let reply: &[u8] = if tail.ends_with(b"\x1b[6n") {
                        b"\x1b[1;1R"
                    } else if tail.ends_with(b"\x1b[c") || tail.ends_with(b"\x1b[0c") {
                        b"\x1b[?1;2c"
                    } else if tail.ends_with(b"\x1b]11;?\x07") || tail.ends_with(b"\x1b]11;?\x1b\\")
                    {
                        // 背景色查询：报深色，让 TUI 走深色主题。
                        b"\x1b]11;rgb:1c1c/1c1c/1c1c\x1b\\"
                    } else {
                        b""
                    };
                    if !reply.is_empty() {
                        if let Ok(mut w) = writer.lock() {
                            let _ = w.write_all(reply);
                            let _ = w.flush();
                        }
                    }
                }
            }
        }
    });
}

fn screen(parser: &Parser, rows: u16) -> Vec<String> {
    let text = parser
        .lock()
        .map(|p| p.screen().contents())
        .unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(|row| row.trim_end().to_string()).collect();
    lines.truncate(usize::from(rows));
    lines
}

/// 打印一块屏幕。第一行是这一步的等待结果，运行器据此断言。
/// 末尾的空行不打印；整屏皆空（被测程序还没画任何东西）时只打等待结果。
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

/// 轮询直到屏幕出现 `needle` 或超时。返回给 `print_block` 的等待结果行。
fn wait_for(parser: &Parser, rows: u16, needle: &str, timeout_ms: u64) -> String {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if wait_condition(&screen(parser, rows), needle) {
            return "[until ok]".to_string();
        }
        if Instant::now() >= deadline {
            return format!("[until TIMEOUT wanted {needle:?}]");
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn run() -> Result<(), String> {
    let args = cli_args();
    let exe = required(&args, "exe").to_string();
    let cwd = required(&args, "cwd").to_string();
    let home = required(&args, "home").to_string();
    let script_path = required(&args, "script").to_string();
    let rows = u16::try_from(number(&args, "rows", 45)).unwrap_or(45);
    let cols = u16::try_from(number(&args, "cols", 130)).unwrap_or(130);
    let settle_ms = number(&args, "settle-ms", 1500);
    let until_timeout = number(&args, "until-timeout-ms", 30_000);
    let startup_until = args
        .get("startup-until")
        .and_then(Option::as_deref)
        .filter(|v| !v.is_empty())
        .unwrap_or("READY");
    let script =
        std::fs::read_to_string(&script_path).map_err(|e| format!("read {script_path}: {e}"))?;
    let steps: Vec<Step> = parse_script(&script);

    let pty_system = NativePtySystem::default();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("openpty: {e}"))?;
    let mut cmd = CommandBuilder::new(&exe);
    cmd.cwd(&cwd);
    // 隔离：不碰真实用户数据。goal.rs 把 DTCLOUD_CODE_HOME 当作数据目录本身。
    cmd.env("HOME", &home);
    cmd.env("USERPROFILE", &home);
    cmd.env("DTCLOUD_CODE_HOME", format!("{home}\\.dtcloud-code"));
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    for (k, v) in env_overrides(&args) {
        cmd.env(k, v);
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("spawn: {e}"))?;
    write_pid_file(&args, child.process_id().unwrap_or(0));
    drop(pair.slave);
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("reader: {e}"))?;
    let writer = Arc::new(Mutex::new(
        pair.master
            .take_writer()
            .map_err(|e| format!("writer: {e}"))?,
    ));
    let parser: Parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 0)));
    spawn_reader(reader, Arc::clone(&writer), Arc::clone(&parser));

    // 启动：等到第一帧就绪，而不是固定睡眠。
    thread::sleep(Duration::from_millis(300));
    let wait = wait_for(&parser, rows, startup_until, until_timeout);
    print_block("startup", &wait, &screen(&parser, rows));

    for (index, step) in steps.iter().enumerate() {
        thread::sleep(Duration::from_millis(step.wait_ms));
        if !step.keys.is_empty() {
            let bytes: Vec<u8> = step.keys.iter().flat_map(|k| k.vt_bytes()).collect();
            writer
                .lock()
                .ok()
                .and_then(|mut w| w.write_all(&bytes).ok())
                .ok_or_else(|| format!("write keys failed at step {}", index + 1))?;
        }
        let lines;
        let wait;
        if let Some(needle) = &step.until {
            wait = wait_for(&parser, rows, needle, until_timeout);
            // 等到之后再多留一小会儿，让同一帧里的其余内容画完。
            thread::sleep(Duration::from_millis(300));
            lines = screen(&parser, rows);
        } else {
            thread::sleep(Duration::from_millis(settle_ms));
            lines = screen(&parser, rows);
            wait = format!("[settled {settle_ms}ms]");
        }
        print_block(&format!("step {} {}", index + 1, step.label), &wait, &lines);
    }

    let status = match child.try_wait() {
        // 用数字码：portable-pty 的 ExitStatus 的 Display 是 "Success" 而不是 0。
        Ok(Some(status)) => format!("child exited: {}", status.exit_code()),
        _ => {
            drop(writer);
            let _ = child.kill();
            let _ = child.wait();
            "child still running → killed".to_string()
        }
    };
    println!("{status}");
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            // 读线程还阻塞在 ConPTY 管道上，显式退出。
            eprintln!("tui-probe: {e}");
            std::process::exit(2)
        }
    }
}
