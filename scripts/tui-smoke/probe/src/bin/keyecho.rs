//! 按键校准工具：把 crossterm（与 dtcode 的 TUI 同版本）收到的每个事件原样
//! 打印出来——按下、松开、焦点、鼠标都打，不做任何过滤。空闲一段时间后退出。
//!
//! 改键位绑定、怀疑某个键在某种终端下到达的形态时，用它配 `tui-probe` /
//! `conhost-probe` 看真实形态。例如同一个 Ctrl+/：
//! 在 ConPTY 下是 `Char('-') + SHIFT | CONTROL`，在传统控制台下是
//! `Char('/') + CONTROL`。
//!
//! 用法：`keyecho [--idle-ms 2500]`（由探针启动，脚本同 TUI）。启动时先打一行
//! `keyecho ready`，让探针的 `--startup-until` 有东西可等——否则启动等待期
//! 一长于空闲时限，按键还没发它就先退出了。

use tui_smoke_probe::{cli_args, number};

fn main() {
    let args = cli_args();
    let idle_ms = number(&args, "idle-ms", 2500);
    if crossterm::terminal::enable_raw_mode().is_err() {
        eprintln!("keyecho: raw mode unavailable (not a terminal?)");
        std::process::exit(2);
    }
    println!("keyecho ready (idle exit after {idle_ms}ms)\r");
    let mut count = 0u32;
    loop {
        match crossterm::event::poll(std::time::Duration::from_millis(idle_ms)) {
            Ok(false) | Err(_) => break,
            Ok(true) => match crossterm::event::read() {
                Ok(event) => {
                    count += 1;
                    println!("#{count} {event:?}\r");
                }
                Err(e) => {
                    println!("read error: {e}\r");
                    break;
                }
            },
        }
    }
    let _ = crossterm::terminal::disable_raw_mode();
    println!("bye ({count} events)\r");
}
