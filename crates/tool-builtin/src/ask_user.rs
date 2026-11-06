//! `ask_user` tool: agent asks the user a clarifying question during execution.
//!
//!对标 OpenCode `question` tool(question.ts + question.txt + schema/question.ts)。
//!OpenCode 用 Effect Deferred 异步会话 + HTTP API 路由 + 多 question 批量 +
//!event bridge 重型,适用于其 server/IDE 集成架构。本仓是终端 REPL agent,
//!单终端同步即可,故做档A 轻量:同步阻塞读 stdin 一行(对标 OpenCode
//!`Question.ask` 的 `Deferred.await`);一次一个问题(对标 OpenCode 批量
//!`questions[]` 数组,本仓 agent 多轮调即可);选项映射到 label(对标
//!OpenCode `Option.label`),用户输数字索引或 label 原文均可,空行/Ctrl-D
//!= "Unanswered"(对标 OpenCode `answers[i]?.length ? ... : "Unanswered"`);
//!不做 custom/multiple 语义的强制(本仓输任意文本即接受,等价 custom=true
//!默认,multiple 留后续档B)。
//!
//!工具是只读的(无文件副作用)。execute 在 tokio 异步上下文里阻塞读 stdin,
//!故用 `tokio::task::spawn_blocking` 包 std `io::stdin()` 阻斥调用,不 stall
//!runtime。

use std::io::IsTerminal;

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

/// One selectable option for a question (对标 OpenCode `Option`).
#[derive(Debug, Clone, Deserialize)]
struct OptionArg {
    /// Display text (1-5 words, concise). 对标 OpenCode `Option.label`.
    label: String,
    /// Explanation of choice. 对标 OpenCode `Option.description`.
    #[serde(default)]
    description: String,
}

/// Parameters for the ask_user tool (对标 OpenCode `Info`/`Prompt`).
#[derive(Debug, Deserialize)]
struct Args {
    /// Complete question. 对标 OpenCode `Info.question`.
    question: String,
    /// Very short label (max 30 chars). 对标 OpenCode `Info.header`.
    #[serde(default)]
    header: String,
    /// Available choices. 对标 OpenCode `Info.options`. Empty = free-form.
    #[serde(default)]
    options: Vec<OptionArg>,
}

/// `ask_user` tool: ask the user a clarifying question during execution.
pub struct AskUser;

impl AskUser {
    /// Render the question + options to stderr and read one line of input
    /// from stdin. Returns the chosen label (or raw text, or "Unanswered").
    ///
    /// Kept as a free function so tests can call it with injected stdin
    /// via `run_with_input` helper (avoids touching the process-global
    /// stdin in unit tests).
    fn render(question: &str, header: &str, options: &[OptionArg]) -> String {
        let mut out = String::new();
        if !header.is_empty() {
            out.push_str(&format!("\x1b[1;36m{header}\x1b[0m\n"));
        }
        out.push_str(&format!("\x1b[1m{question}\x1b[0m\n"));
        for (i, opt) in options.iter().enumerate() {
            if opt.description.is_empty() {
                out.push_str(&format!("  \x1b[1;33m[{i}]\x1b[0m {}\n", opt.label));
            } else {
                out.push_str(&format!(
                    "  \x1b[1;33m[{i}]\x1b[0m {} — \x1b[2m{}\x1b[0m\n",
                    opt.label, opt.description
                ));
            }
        }
        if options.is_empty() {
            out.push_str("\x1b[2m(free-form: type your answer)\x1b[0m\n");
        } else {
            out.push_str("\x1b[2m(enter number or label, blank = skip)\x1b[0m\n");
        }
        out
    }

    /// Resolve a raw user input line against the options list.
    /// Returns the matched label, or the raw input if no match / no options.
    /// Empty input → "Unanswered" (对标 OpenCode `answers[i]?.length ? ... : "Unanswered"`).
    fn resolve(input: &str, options: &[OptionArg]) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return "Unanswered".to_string();
        }
        if options.is_empty() {
            return trimmed.to_string();
        }
        // Numeric index → label.
        if let Ok(idx) = trimmed.parse::<usize>() {
            if let Some(opt) = options.get(idx) {
                return opt.label.clone();
            }
        }
        // Exact label match.
        if let Some(opt) = options.iter().find(|o| o.label == trimmed) {
            return opt.label.clone();
        }
        // Substring label match (lenient: user may type partial label).
        if let Some(opt) = options
            .iter()
            .find(|o| o.label.to_lowercase().contains(&trimmed.to_lowercase()))
        {
            return opt.label.clone();
        }
        // No match — treat as custom answer (custom=true default 对标 OpenCode).
        trimmed.to_string()
    }
}

#[async_trait]
impl Tool for AskUser {
    fn name(&self) -> &'static str {
        "ask_user"
    }

    fn description(&self) -> &'static str {
        "Ask the user a clarifying question during execution. Use when you need to: gather preferences/requirements, clarify ambiguous instructions, get decisions on implementation choices, or offer choices about direction. The user's answer is returned as text. Args: 'question' (complete question), 'header' (very short label, max 30 chars), 'options' (array of {label, description} choices; omit for free-form). The user may type a number index or the label text; blank input returns \"Unanswered\"."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "question": {
                    "type": "string",
                    "description": "Complete question to ask the user"
                },
                "header": {
                    "type": "string",
                    "description": "Very short label (max 30 chars) shown above the question"
                },
                "options": {
                    "type": "array",
                    "description": "Available choices. Omit for free-form text input.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string", "description": "Display text (1-5 words, concise)" },
                            "description": { "type": "string", "description": "Explanation of choice" }
                        },
                        "required": ["label"]
                    }
                }
            },
            "required": ["question"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        if args.question.trim().is_empty() {
            return Err(CoreError::ToolError(
                "ask_user: 'question' must not be empty".to_string(),
            ));
        }

        // 非交互 stdin（CI 管道/</dev/null）下不阻塞读输入——立即返回
        // Unanswered（与空行语义一致），与权限门"Ask fails closed"同原则。
        // 否则 stdin 保持打开但无输入的 CI runner 会把整轮 run 挂死
        // （Copilot CLI 为此提供 --no-ask-user；本仓按 TTY 检测自动降级）。
        // 交互 TTY（REPL / 用户终端里的 run）行为不变：阻塞等待真实输入。
        if !std::io::stdin().is_terminal() {
            eprintln!(
                "\x1b[2m[ask_user] 非交互 stdin：跳过提问（按 Unanswered 处理）：{}\x1b[0m\n",
                args.question
            );
            return Ok("Unanswered".to_string());
        }

        // Render question + options to stderr (对标 OpenCode `events.publish`).
        let rendered = Self::render(&args.question, &args.header, &args.options);
        eprint!("{rendered}");
        std::io::Write::flush(&mut std::io::stderr())
            .map_err(|e| CoreError::ToolError(format!("flush stderr: {e}")))?;

        // Blocking stdin read in spawn_blocking so we don't stall the tokio
        // runtime (对标 OpenCode `Deferred.await` — synchronous here).
        let input = tokio::task::spawn_blocking(|| -> std::io::Result<String> {
            let mut buf = String::new();
            std::io::stdin().read_line(&mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("read stdin join: {e}")))?
        .map_err(|e| CoreError::ToolError(format!("read stdin: {e}")))?;

        let answer = Self::resolve(&input, &args.options);

        Ok(format!(
            "User answered: \"{answer}\". You can now continue with the user's answer in mind."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_with_options_shows_indexed_choices() {
        let opts = vec![
            OptionArg {
                label: "yes".into(),
                description: "proceed".into(),
            },
            OptionArg {
                label: "no".into(),
                description: String::new(),
            },
        ];
        let out = AskUser::render("Proceed?", "Decision", &opts);
        assert!(out.contains("Decision"), "header shown: {out}");
        assert!(out.contains("Proceed?"), "question shown: {out}");
        // Option lines wrap the index in ANSI: `  [1;33m[0][0m yes — ...`.
        assert!(out.contains("[0]"), "indexed option 0: {out}");
        assert!(out.contains("yes"), "option 0 label: {out}");
        assert!(out.contains("[1]"), "indexed option 1: {out}");
        assert!(out.contains("no\n"), "option 1 label: {out}");
        assert!(out.contains("proceed"), "description shown: {out}");
        assert!(out.contains("enter number or label"), "hint shown: {out}");
    }

    #[test]
    fn render_free_form_when_no_options() {
        let out = AskUser::render("What name?", "", &[]);
        assert!(out.contains("What name?"));
        assert!(out.contains("free-form"));
        assert!(!out.contains("enter number"));
    }

    #[test]
    fn render_omits_empty_header() {
        let out = AskUser::render("Q?", "", &[]);
        // Header line absent (no leading blank ANSI block).
        assert!(!out.contains("\n\n\n"));
        assert!(out.starts_with("\x1b[1mQ?"));
    }

    #[test]
    fn render_omits_empty_description() {
        let opts = vec![OptionArg {
            label: "x".into(),
            description: String::new(),
        }];
        let out = AskUser::render("Q?", "", &opts);
        // Index is wrapped in ANSI color codes: `  [1;33m[0][0m x\n`.
        assert!(out.contains("x\n"));
        assert!(!out.contains("—"));
    }

    #[test]
    fn resolve_empty_returns_unanswered() {
        assert_eq!(AskUser::resolve("", &[]), "Unanswered");
        assert_eq!(AskUser::resolve("   \n", &[]), "Unanswered");
    }

    #[test]
    fn resolve_free_form_returns_trimmed_input() {
        assert_eq!(AskUser::resolve("  hello world  ", &[]), "hello world");
    }

    #[test]
    fn resolve_numeric_index_maps_to_label() {
        let opts = vec![
            OptionArg {
                label: "yes".into(),
                description: String::new(),
            },
            OptionArg {
                label: "no".into(),
                description: String::new(),
            },
        ];
        assert_eq!(AskUser::resolve("0", &opts), "yes");
        assert_eq!(AskUser::resolve("1", &opts), "no");
    }

    #[test]
    fn resolve_out_of_range_index_falls_back_to_custom() {
        let opts = vec![OptionArg {
            label: "yes".into(),
            description: String::new(),
        }];
        assert_eq!(AskUser::resolve("9", &opts), "9");
    }

    #[test]
    fn resolve_exact_label_match() {
        let opts = vec![
            OptionArg {
                label: "yes".into(),
                description: String::new(),
            },
            OptionArg {
                label: "no".into(),
                description: String::new(),
            },
        ];
        assert_eq!(AskUser::resolve("yes", &opts), "yes");
        assert_eq!(AskUser::resolve("no", &opts), "no");
    }

    #[test]
    fn resolve_substring_label_match_lenient() {
        let opts = vec![
            OptionArg {
                label: "Use PostgreSQL".into(),
                description: String::new(),
            },
            OptionArg {
                label: "Use SQLite".into(),
                description: String::new(),
            },
        ];
        assert_eq!(AskUser::resolve("postgres", &opts), "Use PostgreSQL");
        assert_eq!(AskUser::resolve("sqlite", &opts), "Use SQLite");
    }

    #[test]
    fn resolve_no_match_returns_custom_text() {
        let opts = vec![OptionArg {
            label: "yes".into(),
            description: String::new(),
        }];
        assert_eq!(AskUser::resolve("maybe", &opts), "maybe");
    }

    #[tokio::test]
    async fn execute_empty_question_errors() {
        let err = AskUser
            .execute(serde_json::json!({ "question": "   " }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("must not be empty"));
    }

    #[tokio::test]
    async fn execute_missing_question_errors() {
        let err = AskUser
            .execute(serde_json::json!({ "header": "H" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn name_and_read_only() {
        assert_eq!(AskUser.name(), "ask_user");
        assert!(AskUser.read_only());
    }

    #[test]
    fn schema_has_required_question_and_optional_options() {
        let s = AskUser.schema();
        let props = s["properties"].as_object().unwrap();
        assert!(props.contains_key("question"));
        assert!(props.contains_key("header"));
        assert!(props.contains_key("options"));
        let required = s["required"].as_array().unwrap();
        assert_eq!(required.len(), 1);
        assert_eq!(required[0], "question");
    }
}
