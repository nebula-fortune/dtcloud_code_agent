pub(super) async fn handle_skill_args(rest: &str, session_id: String) {
    if rest.is_empty() {
        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();
        let skills = registry.list();
        if skills.is_empty() {
            eprintln!("\x1b[33m没有可用的技能。\x1b[0m");
            eprintln!("技能目录: ~/.dtcloud-code/skills/ 或 .dtcloud-code/skills/");
        } else {
            eprintln!("\n\x1b[1m可用技能 ({}):\x1b[0m", skills.len());
            for skill in &skills {
                let invocable = if skill.user_invocable {
                    ""
                } else {
                    " [仅 LLM]"
                };
                eprintln!(
                    "  \x1b[1;36m{}\x1b[0m — {}{}",
                    skill.name, skill.description, invocable
                );
            }
            eprintln!();
            eprintln!("用法: /skill <name> [args]");
        }
        return;
    }
    let mut parts = rest.splitn(2, ' ');
    let name = parts.next().unwrap_or("");
    let args = parts.next().unwrap_or("");
    let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
    registry.load_all();
    // /skill 在 run() 之外执行，需手动纳入 SESSION_ID task_local 作用域。
    match dtcloud_code_core::SESSION_ID
        .scope(session_id, registry.resolve_async(name, args))
        .await
    {
        Some(expanded) => {
            eprintln!("\x1b[90m--- 技能 {name} 展开 ---\x1b[0m");
            eprintln!("{expanded}");
            eprintln!("\x1b[90m--- 结束 ---\x1b[0m");
        }
        None => {
            eprintln!("\x1b[31m未找到技能: {name}\x1b[0m");
            eprintln!("用 /skill 查看可用技能列表。");
        }
    }
}

pub(super) async fn handle_image_args(path: &str) {
    if path.is_empty() {
        eprintln!("\x1b[33m用法:\x1b[0m /image <图片路径>");
        return;
    }
    let tool = dtcloud_code_tool_builtin::read_image::ReadImage;
    let args = serde_json::json!({ "path": path, "metadata_only": false });
    match dtcloud_code_core::tool::Tool::execute(&tool, args).await {
        Ok(output) => {
            let lines: Vec<&str> = output.lines().collect();
            let meta_lines = lines
                .iter()
                .take_while(|line| !line.starts_with("base64:"))
                .count();
            for line in &lines[..meta_lines] {
                eprintln!("  {line}");
            }
            if meta_lines < lines.len() {
                if let Some(length) = lines.iter().find(|line| line.starts_with("base64_length:")) {
                    eprintln!("  {length}");
                }
                eprintln!(
                    "  \x1b[90m(base64 payload omitted for display — tool has full data)\x1b[0m"
                );
            }
        }
        Err(e) => eprintln!("\x1b[31mError:\x1b[0m {e}"),
    }
}
