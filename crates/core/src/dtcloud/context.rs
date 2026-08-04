//! 注入 system prompt 的 DTCloud 环境/意图上下文构建。

use super::{
    build_dtcloud_plus_context, database_info, detect_dtcloud, dtcloud_addons_ai_dir,
    dtcloud_base_path, list_available_modules,
};

/// 检测用户输入是否暗示 DTCloud 项目意图（用于框架未安装时提示）。
///
/// 轻量关键词检测，只在 `detect_dtcloud() == false` 时调用一次，
/// 不阻塞聊天流程。
pub fn is_dtcloud_intent(text: &str) -> bool {
    let lower = text.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "dtcloud",
        "odoo",
        "__manifest__",
        "模块",
        "addon",
        "demo",
        "模型",
        "qweb",
        "ir.model",
        "res.partner",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 构建注入 system prompt 的 DTCloud 环境上下文。
///
/// `detect_dtcloud() == true` 时返回环境路径 + 启动命令 + 模块摘要表。
/// 模块摘要表只含模块名+说明（不含模型清单），完整模型清单通过
/// `dtcloud_modules` 工具按需查询，避免占用过多 token。
/// `detect_dtcloud() == false` 时返回 `None`。
pub fn build_dtcloud_context() -> Option<String> {
    if !detect_dtcloud() {
        return None;
    }
    let framework = dtcloud_base_path();
    let addons_ai = dtcloud_addons_ai_dir();
    let framework_str = framework.display();
    let addons_ai_str = addons_ai.display();

    // 扫描可用模块，生成摘要表（仅名称+说明+依赖数）
    let modules = list_available_modules();
    let module_table = if modules.is_empty() {
        String::from("  (暂无已安装模块)\n")
    } else {
        let mut rows = String::new();
        rows.push_str("| 模块名 | 说明 | 依赖数 |\n|--------|------|--------|\n");
        for m in modules.iter().take(30) {
            let summary: String = if m.summary.is_empty() {
                "(无说明)".to_string()
            } else {
                m.summary.chars().take(40).collect()
            };
            rows.push_str(&format!(
                "| {} | {} | {} |\n",
                m.name,
                summary,
                m.depends.len()
            ));
        }
        if modules.len() > 30 {
            rows.push_str(&format!(
                "| ... | (共 {} 个，用 dtcloud_modules 查看全部) | |\n",
                modules.len()
            ));
        }
        rows
    };

    let module_count = modules.len();
    let venv_path = framework.join(".venv");
    let venv_str = venv_path.display();
    let db_info = database_info().unwrap_or_default();
    let plus_info = build_dtcloud_plus_context().unwrap_or_default();
    Some(format!(
        r#"## DTCloud 开发环境

- **框架路径**: {framework_str}
- **虚拟环境**: {venv_str}（所有开发/运行必须在 venv 中，禁止用系统 Python）
- **AI 模块目录**: {addons_ai_str}（AI 生成的模块放这里，与官方 addons/ 区分）
- **激活 venv**: `source {venv_str}/bin/activate`
- **启动服务**: `cd {framework_str} && source .venv/bin/activate && python3 odoo-bin --addons-path=addons,addons_ai -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud`
- **安装模块**: `python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **更新模块**: `python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **安装依赖**: `{venv_str}/bin/pip install -r requirements.txt`

### 可复用模块（共 {module_count} 个）

{module_table}
使用 `dtcloud_modules` 工具查询模块详情和模型清单：
- `dtcloud_modules(action="list")` — 列出所有模块
- `dtcloud_modules(action="detail", module="sale")` — 查看模块依赖和 manifest
- `dtcloud_modules(action="models", module="sale")` — 查看模块暴露的模型

**复用方式**：在新模块的 `__manifest__.py` 中声明 `'depends': ['模块名']`，即可继承该模块的模型扩展功能。创建模块时必须放在 `{addons_ai_str}` 目录下。{db_info}{plus_info}

### 开发工作流（推荐顺序）

1. **查询可复用模块**: `dtcloud_modules(action="search", keyword="关键词")`
2. **生成模块骨架**: `dtcloud_scaffold(name="模块名", models=[...])`
   — 可选 `generate_vue=true` 生成 DTCloud 前端，`generate_mobile_api=true` 生成 Flutter API
3. **启动 dev server**: `dtcloud_server(action="start")`（一次启动，代码编辑自动热重载）
4. **安装模块**: `dtcloud_validate(action="install", module="模块名")`（首次必须）
5. **编辑代码**: 随意编辑 Python/XML，`--dev=reload` 自动生效
6. **结构变更后更新**: 修改了字段/depends/新增文件后，必须 `dtcloud_validate(action="update", module="模块名")` 更新数据库 schema
7. **测试**: `dtcloud_validate(action="test", module="模块名")`
8. **查日志诊断**: `dtcloud_server(action="logs")` 或 `dtcloud_server(action="status")`
9. **会话结束**: `dtcloud_server(action="stop")`

**关键区别**：
- `--dev=reload` 只重载 Python 代码，**不修改数据库表结构**
- `dtcloud_validate(update)` 才会同步数据库 schema（新增字段、修改字段类型、加载新视图）
- 新模块首次必须 `install`，后续代码修改只需 `update`（结构变更时）"#
    ))
}
