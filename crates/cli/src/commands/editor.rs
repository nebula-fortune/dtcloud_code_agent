//! External editor helper: opens $EDITOR for composing long messages.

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
        return Err(std::io::Error::other(
            format!("Editor '{}' exited with error", editor),
        ));
    }

    let content = tokio::fs::read_to_string(&tmp).await?;
    let cleaned: String = content
        .lines()
        .filter(|l| !l.starts_with('#'))  // strip comment lines
        .collect::<Vec<&str>>()
        .join("\n")
        .trim()
        .to_string();

    let _ = tokio::fs::remove_file(&tmp).await;
    Ok(cleaned)
}
