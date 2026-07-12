//! 预装 Skills 嵌入模块 — 编译时将 builtin_skills/ 目录打包进二进制。

use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../builtin_skills/"]
pub struct BuiltinSkills;

impl BuiltinSkills {
    /// 获取所有嵌入的 SKILL.md 文件，返回 (相对路径, 文件内容) 对。
    pub fn get_all() -> Vec<(String, String)> {
        let mut result = Vec::new();
        for path in Self::iter() {
            let path = path.into_owned();
            if path.ends_with("SKILL.md") {
                if let Some(file) = Self::get(&path) {
                    if let Ok(content) = std::str::from_utf8(&file.data) {
                        result.push((path, content.to_string()));
                    }
                }
            }
        }
        result
    }
}
