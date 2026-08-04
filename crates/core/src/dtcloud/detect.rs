//! DTCloud 项目与企业规范的本地检测。

use std::path::Path;

use super::{company_ai_rules_path, dtcloud_base_path};

/// 检测本地是否已克隆 DTCloud 仓库。
pub fn detect_dtcloud() -> bool {
    let path = dtcloud_base_path();
    path.join(".git").exists() || path.join("__manifest__.py").exists()
}

/// 检测本地是否已克隆企业级 AI 规范。
pub fn detect_company_ai_rules() -> bool {
    company_ai_rules_path().join(".git").exists()
}

/// 检测当前目录是否已是 DTCloud 项目（有 manifest 或 odoo 特征文件）。
pub fn is_dtcloud_project(dir: &Path) -> bool {
    // 检查常见 DTCloud/Odoo 项目特征
    let markers = [
        "__manifest__.py",
        "__odoo__.py",
        "odoo-bin",
        "odoo",
        "odoo.py",
        "requirements.txt",
        "docker-compose.yml",
    ];
    for marker in &markers {
        if dir.join(marker).exists() {
            return true;
        }
    }
    // 检查是否有 Odoo 风格的 manifest 在子目录中
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join("__manifest__.py").exists() {
                return true;
            }
        }
    }
    false
}
