use super::git;
use super::{
    company_ai_rules_path, dtcloud_code_dir_required, COMPANY_AI_RULES_REPO,
};

/// 克隆企业级 AI 规范仓库到 `~/.dtcloud-code/company-ai-rules/`。
pub fn clone_company_ai_rules() -> Result<(), String> {
    let target = company_ai_rules_path();
    if target.exists() {
        // 已存在，尝试更新
        eprintln!("📋 企业级 AI 规范已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = git::run_git()
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有规范。");
        }
        return Ok(());
    }

    eprintln!("📋 正在克隆企业级 AI 规范...");
    eprintln!("   来源: {COMPANY_AI_RULES_REPO}");
    eprintln!("   目标: {}", target.display());

    std::fs::create_dir_all(dtcloud_code_dir_required())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = git::run_git()
        .args([
            "clone",
            "--depth",
            "1",
            COMPANY_AI_RULES_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆企业级 AI 规范失败。请检查网络连接后重试。\n   git clone {COMPANY_AI_RULES_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ 企业级 AI 规范克隆完成");
    Ok(())
}
