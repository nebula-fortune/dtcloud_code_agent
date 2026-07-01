//! External editor helper: opens $EDITOR for composing long messages.

/// Strip comment lines (starting with `#`) and trim whitespace.
pub fn clean_editor_output(content: &str) -> String {
    content
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<&str>>()
        .join("\n")
        .trim()
        .to_string()
}

/// Open an external editor ($EDITOR / vi) for composing a long message.
/// Writes `initial` text into a temp file, spawns $EDITOR, waits for it to
/// close, then reads the file contents back.
pub async fn edit_with_external_editor(initial: &str) -> std::io::Result<String> {
    let editor = std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_string());

    let tmp = std::env::temp_dir().join("dtcloud-code-edit-msg.txt");
    if !initial.is_empty() {
        tokio::fs::write(&tmp, initial).await?;
    } else {
        // Write a helpful comment as guidance.
        tokio::fs::write(&tmp, "# Write your message here. Save and exit to send.\n").await?;
    }

    let status = tokio::process::Command::new(&editor)
        .arg(&tmp)
        .status()
        .await?;

    if !status.success() {
        return Err(std::io::Error::other(format!(
            "Editor '{}' exited with error",
            editor
        )));
    }

    let content = tokio::fs::read_to_string(&tmp).await?;
    let cleaned = clean_editor_output(&content);

    let _ = tokio::fs::remove_file(&tmp).await;
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_editor_output_strips_comments() {
        let input = "# This is a comment\nactual content\n# another comment";
        assert_eq!(clean_editor_output(input), "actual content");
    }

    #[test]
    fn test_clean_editor_output_trims_whitespace() {
        let input = "  hello world  ";
        assert_eq!(clean_editor_output(input), "hello world");
    }

    #[test]
    fn test_clean_editor_output_empty() {
        assert_eq!(clean_editor_output(""), "");
    }

    #[test]
    fn test_clean_editor_output_all_comments() {
        let input = "# line 1\n# line 2\n  ";
        assert_eq!(clean_editor_output(input), "");
    }

    #[test]
    fn test_clean_editor_output_mixed() {
        let input = "# header\nbody\n# footer\n  \ntrailing";
        assert_eq!(clean_editor_output(input), "body\n  \ntrailing");
    }
}
