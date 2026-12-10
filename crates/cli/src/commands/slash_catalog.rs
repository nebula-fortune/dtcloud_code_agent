//! 跨端斜杠命令能力目录。数据与 Desktop/WebUI 共用同一份 JSON，避免帮助和补全漂移。

use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SlashCommand {
    name: String,
    aliases: Vec<String>,
    usage: String,
    description_zh: String,
    clients: Vec<String>,
}

static COMMANDS: LazyLock<Vec<SlashCommand>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../packages/shared-ui/src/data/slash_commands.json"
    ))
    .expect("共享斜杠命令目录必须是有效 JSON")
});

pub(crate) fn render_help(client: &str, compact: bool) -> String {
    let mut output = String::from(if compact {
        "\x1b[1;36m可用斜杠命令:\x1b[0m\n"
    } else {
        "\x1b[1m斜杠命令:\x1b[0m\n"
    });
    for command in COMMANDS
        .iter()
        .filter(|command| command.clients.iter().any(|candidate| candidate == client))
    {
        debug_assert!(command.usage.starts_with(&command.name));
        let aliases = if command.aliases.is_empty() {
            String::new()
        } else {
            format!(" ({})", command.aliases.join(", "))
        };
        output.push_str(&format!(
            "  {:<24} — {}{}\n",
            command.usage, command.description_zh, aliases
        ));
    }
    output.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_names_are_unique_and_capabilities_are_filtered() {
        let mut names = HashSet::new();
        for command in COMMANDS.iter() {
            assert!(
                names.insert(command.name.as_str()),
                "重复命令: {}",
                command.name
            );
        }

        let tui = render_help("tui", false);
        assert!(tui.contains("/compact"));
        // /recall 与 /compact 成对：压缩折叠的消息只能靠它取回原文。
        assert!(tui.contains("/recall"));
        assert!(!tui.contains("/create-module"));
        let repl = render_help("repl", false);
        assert!(repl.contains("/plan"));
        assert!(repl.contains("/recall"));
        assert!(!repl.contains("/sidebar"));
        // /checkpoint 自 B2-2 起三端（web/tui/repl）进目录。
        let web = render_help("web", false);
        assert!(web.contains("/checkpoint"));
        assert!(web.contains("/watch"));
        assert!(repl.contains("/checkpoint"));
    }
}
