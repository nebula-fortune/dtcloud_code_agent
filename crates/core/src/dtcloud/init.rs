use super::git;
use super::{
    ask_confirm, ask_dtcloud_project, clone_company_ai_rules, detect_company_ai_rules,
    detect_dtcloud, dtcloud_base_path, dtcloud_code_dir_required, ensure_database,
    setup_dtcloud_environment, DTCLOUD_REPO,
};

/// 克隆 DTCloud 仓库到 `~/.dtcloud-code/dtcloud/`。
pub fn clone_dtcloud() -> Result<(), String> {
    let target = dtcloud_base_path();
    if target.exists() {
        // 已存在，尝试更新
        eprintln!("📦 DTCloud 已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = git::run_git()
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有代码。");
        }
        return Ok(());
    }

    eprintln!("📦 正在克隆 DTCloud 仓库...");
    eprintln!("   来源: {DTCLOUD_REPO}");
    eprintln!("   目标: {}", target.display());

    // 确保父目录存在
    std::fs::create_dir_all(dtcloud_code_dir_required())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = git::run_git()
        .args([
            "clone",
            "--depth",
            "1",
            DTCLOUD_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        // 清理可能的部分克隆
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆 DTCloud 失败。请检查网络连接后重试。\n   git clone {DTCLOUD_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ DTCloud 克隆完成");
    Ok(())
}

/// 确保 DTCloud 环境就绪。
///
/// 如果 DTCloud 尚未克隆，询问用户是否正在开发 DTCloud 项目（默认是），
/// 确认后自动克隆仓库、安装依赖，并拉取企业级 AI 规范。
///
/// 返回 `true` 表示环境已就绪（或用户选择跳过 DTCloud），
/// 返回 `false` 表示用户明确拒绝 DTCloud 项目。
pub fn ensure_dtcloud_environment() -> Result<bool, String> {
    // 如果 DTCloud 已经存在，直接返回就绪
    if detect_dtcloud() {
        // 确保 AI 规范也已就绪
        if !detect_company_ai_rules() {
            eprintln!("\n📋 检测到 DTCloud 环境，但未找到企业级 AI 规范。");
            if ask_confirm("是否拉取企业级 AI 规范？", true) {
                clone_company_ai_rules()?;
            }
        }
        // 确保 Python 虚拟环境就绪
        let dtcloud_path = dtcloud_base_path();
        let venv_path = dtcloud_path.join(".venv");
        if !venv_path.join("bin").join("python").exists()
            && ask_confirm("是否设置 Python 虚拟环境并安装依赖？", true)
        {
            setup_dtcloud_environment(&dtcloud_path)?;
        }
        // 确保 PostgreSQL 数据库就绪
        ensure_database()?;
        return Ok(true);
    }

    // DTCloud 不存在，询问用户
    if !ask_dtcloud_project() {
        return Ok(false); // 用户明确拒绝
    }

    eprintln!("\n🚀 正在初始化 DTCloud 开发环境...");

    // 1. 克隆 DTCloud
    clone_dtcloud()?;

    // 2. 克隆企业级 AI 规范
    if ask_confirm("是否拉取企业级 AI 开发规范？", true) {
        clone_company_ai_rules()?;
    }

    // 3. 设置 Python 环境
    if ask_confirm("是否自动安装 Python 依赖？", true) {
        let dtcloud_path = dtcloud_base_path();
        setup_dtcloud_environment(&dtcloud_path)?;
    }

    // 4. 设置 PostgreSQL 数据库
    ensure_database()?;

    eprintln!("\n✅ DTCloud 开发环境初始化完成！");
    Ok(true)
}
