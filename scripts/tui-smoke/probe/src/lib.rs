//! 两个探针共用的部分：命令行参数、按键脚本、屏幕匹配。
//!
//! 按键脚本每行四个字段，制表符分隔：
//!
//! ```text
//! <等待毫秒>\t<按键>\t<标签>\t<等到出现的文本>
//! ```
//!
//! 「等待毫秒」在上一步之后、发送按键之前等待；「按键」见 [`parse_keys`]；
//! 「标签」用于给屏幕输出分块；第四个字段可省略——给出时探针发送按键后会
//! 轮询屏幕，直到某一行包含该文本（或超时）才输出这一块，这样场景不依赖
//! 机器快慢。以 `#` 开头的行是注释。
//!
//! 第四个字段以 `!` 开头表示「等到这段文本消失」，见 [`wait_condition`]。

use std::collections::BTreeMap;

/// 一次要注入的按键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Esc,
    Backspace,
    /// Ctrl + 字母或斜杠。
    Ctrl(char),
    Up,
    Down,
}

impl Key {
    /// 传统 ANSI 终端 / ConPTY 路径上的字节序列。
    #[must_use]
    pub fn vt_bytes(&self) -> Vec<u8> {
        match self {
            Self::Char(c) => c.to_string().into_bytes(),
            Self::Enter => vec![b'\r'],
            Self::Tab => vec![b'\t'],
            Self::Esc => vec![0x1b],
            Self::Backspace => vec![0x7f],
            Self::Ctrl(c) => vec![control_code(*c)],
            Self::Up => vec![0x1b, b'[', b'A'],
            Self::Down => vec![0x1b, b'[', b'B'],
        }
    }
}

/// Ctrl+字符对应的控制码（字母 → 1..26，斜杠 → 0x1F）。
#[must_use]
pub fn control_code(c: char) -> u8 {
    match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '/' => 0x1f,
        other => other as u8,
    }
}

/// 解析按键写法：普通字符原样；`\r` `\t` `\e`(Esc) `\x7f`(退格)；
/// `\x01`..`\x1a` 是 Ctrl+字母，`\x1f` 是 Ctrl+/；`\x1b[A` / `\x1b[B` 是上下
/// 方向键；`\\` 是反斜杠本身。
///
/// # Panics
/// 遇到不认识的转义时 panic——脚本写错应当立刻暴露，而不是静默少发按键。
pub fn parse_keys(spec: &str) -> Vec<Key> {
    let mut out = Vec::new();
    let mut chars = spec.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(Key::Char(c));
            continue;
        }
        match chars.next() {
            Some('r') => out.push(Key::Enter),
            Some('t') => out.push(Key::Tab),
            Some('e') => out.push(Key::Esc),
            Some('\\') => out.push(Key::Char('\\')),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                let byte =
                    u8::from_str_radix(&hex, 16).unwrap_or_else(|_| panic!("bad escape \\x{hex}"));
                match byte {
                    0x7f => out.push(Key::Backspace),
                    0x1f => out.push(Key::Ctrl('/')),
                    0x01..=0x1a => out.push(Key::Ctrl((b'a' + byte - 1) as char)),
                    0x1b => {
                        if chars.next() == Some('[') {
                            match chars.next() {
                                Some('A') => out.push(Key::Up),
                                Some('B') => out.push(Key::Down),
                                other => panic!("unsupported escape \\x1b[{other:?}"),
                            }
                        } else {
                            out.push(Key::Esc);
                        }
                    }
                    other => panic!("unsupported escape \\x{other:02x}"),
                }
            }
            other => panic!("unsupported escape \\{other:?}"),
        }
    }
    out
}

/// 脚本里的一步。
#[derive(Debug, Clone)]
pub struct Step {
    pub wait_ms: u64,
    pub keys: Vec<Key>,
    pub label: String,
    /// 发送按键之后要等到出现的文本；`None` 表示固定等待一段稳定时间。
    pub until: Option<String>,
}

/// 解析整个脚本。空行与 `#` 开头的行忽略。
pub fn parse_script(text: &str) -> Vec<Step> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split('\t');
            let wait_ms: u64 = fields
                .next()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let keys = parse_keys(fields.next().unwrap_or(""));
            let label = fields.next().unwrap_or("").trim().to_string();
            let until = fields
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Step {
                wait_ms,
                keys,
                label,
                until,
            }
        })
        .collect()
}

/// 命令行里 `--name value` 形式的参数。
pub fn cli_args() -> BTreeMap<String, Option<String>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut map = BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let item = &args[index];
        if let Some(name) = item.strip_prefix("--") {
            let value = args.get(index + 1).filter(|v| !v.starts_with("--"));
            map.insert(name.to_string(), value.cloned());
            index += if value.is_some() { 2 } else { 1 };
        } else {
            index += 1;
        }
    }
    map
}

/// 必填的字符串参数。
///
/// # Panics
/// 参数缺失时 panic 并指出名字。
pub fn required<'a>(args: &'a BTreeMap<String, Option<String>>, name: &str) -> &'a str {
    args.get(name)
        .and_then(Option::as_deref)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| panic!("missing {name}"))
}

/// 整数参数，缺失或不可解析时取默认值。
pub fn number(args: &BTreeMap<String, Option<String>>, name: &str, default: u64) -> u64 {
    args.get(name)
        .and_then(Option::as_deref)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// `K=V;K=V` 形式的环境变量覆盖，原样透传给被测程序。
pub fn env_overrides(args: &BTreeMap<String, Option<String>>) -> Vec<(String, String)> {
    args.get("env")
        .and_then(Option::as_deref)
        .map(|spec| {
            spec.split(';')
                .filter_map(|pair| pair.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// 把被测进程的 PID 写到 `--pid-file`（如果给了）。探针自己被杀掉（运行器
/// 超时）时来不及收掉被测进程，运行器据此清理，不留隐藏的孤儿窗口。
pub fn write_pid_file(args: &BTreeMap<String, Option<String>>, pid: u32) {
    if let Some(path) = args
        .get("pid-file")
        .and_then(Option::as_deref)
        .filter(|p| !p.is_empty())
    {
        // 写不进去不影响探针工作：最坏情况是超时后留一个孤儿，由人收。
        let _ = std::fs::write(path, pid.to_string());
    }
}

/// 屏幕里是否有某一行包含 `needle`。
#[must_use]
pub fn screen_contains(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|line| line.contains(needle))
}

/// 等待条件是否满足。条件就是脚本第四个字段的原样文本：以 `!` 开头表示
/// 「等到这段文本**消失**」——按键前后两帧都包含同一段文字时（比如按 Tab
/// 把建议填进输入框，文字没变、只是提示尾串没了），只能靠消失来区分。
#[must_use]
pub fn wait_condition(lines: &[String], until: &str) -> bool {
    match until.strip_prefix('!') {
        Some(gone) => !screen_contains(lines, gone),
        None => screen_contains(lines, until),
    }
}

/// 传统控制台把一个宽字符的两格都存成同一个字符，读出来每个汉字都成对出现；
/// 显示和匹配之前把紧挨着重复的非 ASCII 字符折回一个（汉字、全角标点，以及
/// `· ⇧ ● ▌` 这类在这个代码页下按双宽渲染的符号）。制表符（`─│┌┐` 等）是
/// 单宽的，它们的重复是真实内容，不动。
///
/// 已知局限：文本里真的连写两个相同非 ASCII 字符时也会被折半——这些屏幕上
/// 不会出现，用来做包含匹配足够了。
#[must_use]
pub fn fold_doubled_wide(line: &str) -> String {
    let is_box_drawing = |c: char| ('\u{2500}'..='\u{257f}').contains(&c);
    let mut out = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let doubled = chars.get(index + 1) == Some(&ch) && ch >= '\u{80}' && !is_box_drawing(ch);
        out.push(ch);
        index += if doubled { 2 } else { 1 };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{control_code, fold_doubled_wide, parse_keys, parse_script, Key};

    #[test]
    fn keys_parse_plain_text_escapes_and_control_keys() {
        assert_eq!(
            parse_keys("ab\\r\\t\\e\\x7f"),
            vec![
                Key::Char('a'),
                Key::Char('b'),
                Key::Enter,
                Key::Tab,
                Key::Esc,
                Key::Backspace,
            ]
        );
        // Ctrl+/ 与 Ctrl+字母、方向键、反斜杠。
        assert_eq!(
            parse_keys("\\x1f\\x02\\x1b[A\\x1b[B\\\\"),
            vec![
                Key::Ctrl('/'),
                Key::Ctrl('b'),
                Key::Up,
                Key::Down,
                Key::Char('\\')
            ]
        );
        assert_eq!(parse_keys("你好"), vec![Key::Char('你'), Key::Char('好')]);
    }

    #[test]
    fn control_codes_match_the_terminal() {
        assert_eq!(control_code('a'), 1);
        assert_eq!(control_code('z'), 26);
        assert_eq!(control_code('b'), 2);
        assert_eq!(control_code('/'), 0x1f);
        assert_eq!(Key::Ctrl('/').vt_bytes(), vec![0x1f]);
        assert_eq!(Key::Up.vt_bytes(), vec![0x1b, b'[', b'A']);
    }

    #[test]
    fn script_fields_and_comments() {
        // 制表符是真实字符；回车写成脚本里的转义（反斜杠 + r）。
        let script = "# 注释\n\n0\tabc\\r\t打字\t│abc\n500\t\t等一轮结束\tCOMPLETED\n";
        let steps = parse_script(script);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].label, "打字");
        assert_eq!(steps[0].until.as_deref(), Some("│abc"));
        assert_eq!(
            steps[0].keys,
            vec![Key::Char('a'), Key::Char('b'), Key::Char('c'), Key::Enter]
        );
        assert!(steps[1].keys.is_empty());
        assert_eq!(steps[1].wait_ms, 500);
        assert_eq!(steps[1].until.as_deref(), Some("COMPLETED"));
    }

    #[test]
    fn legacy_screens_fold_doubled_wide_chars_but_keep_box_drawing() {
        assert_eq!(
            fold_doubled_wide(" 资资源源管管理理器器  0"),
            " 资源管理器  0"
        );
        assert_eq!(
            fold_doubled_wide("▌▌ 自自动动驾驾驶驶:关关闭闭"),
            "▌ 自动驾驶:关闭"
        );
        // `··` 在传统控制台里是一个按双宽渲染的「·」。
        assert_eq!(fold_doubled_wide("聚聚焦焦 ·· 点点击击"), "聚焦 · 点击");
        // 制表符是单宽的，重复是真实内容；ASCII 不动。
        assert_eq!(fold_doubled_wide("─────│abc"), "─────│abc");
    }

    #[test]
    fn screen_contains_matches_a_line() {
        let lines = vec!["● READY BUILD".to_string(), "│ abc".to_string()];
        assert!(super::screen_contains(&lines, "READY"));
        assert!(!super::screen_contains(&lines, "RUNNING"));
    }

    #[test]
    fn wait_condition_supports_wait_until_gone() {
        let before = vec!["│运行测试，验证以上修改  ⇥Tab 填入".to_string()];
        let after = vec!["│运行测试，验证以上修改".to_string()];
        // 正向等待：两帧都满足，区分不了 Tab 按下没有。
        assert!(super::wait_condition(&before, "│运行测试，验证以上修改"));
        assert!(super::wait_condition(&after, "│运行测试，验证以上修改"));
        // 「等到消失」：只有 Tab 之后那一帧满足。
        assert!(!super::wait_condition(&before, "!Tab 填入"));
        assert!(super::wait_condition(&after, "!Tab 填入"));
    }

    #[test]
    fn pid_file_is_written_only_when_requested() {
        let dir = std::env::temp_dir().join(format!("tui-smoke-pid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("child.pid");
        let mut args = std::collections::BTreeMap::new();
        super::write_pid_file(&args, 42);
        assert!(!path.exists());
        args.insert(
            "pid-file".to_string(),
            Some(path.to_string_lossy().into_owned()),
        );
        super::write_pid_file(&args, 4242);
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("4242"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
