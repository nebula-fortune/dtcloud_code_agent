//! 注入 system prompt 的 DTCloud 环境/意图上下文构建。

use super::{build_dtcloud_plus_context, detect_dtcloud, dtcloud_addons_ai_dir, dtcloud_base_path};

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
/// **只放静态骨架**：框架/venv/addons_ai 路径、启动与安装命令、开发工作流。
/// 这些在一次会话内不会变，重复注入没有代价。
///
/// 易变状态一律**不进** prompt，改由工具实时查询。此前每次启动把模块表与
/// 数据库状态烧进 system prompt，之后整个会话都用这份启动时的快照做决策：
/// 新建的模块它看不见、停掉的数据库它以为还在、dev server 起停也对不上——
/// 这正是「agent 对不上话」的一部分成因。
/// - 模块清单 → `dtcloud_modules(action="list"|"search"|"detail"|"models")`
///   （实时扫描 `__manifest__.py`，包含本会话内新建的模块）
/// - 数据库状态 → `dtcloud_server(action="db")`
/// - dev server 状态/日志 → `dtcloud_server(action="status"|"logs")`
///
/// 顺带收益：启动时不再全量扫描模块目录、不再跑 psql 子进程探测。
///
/// `detect_dtcloud() == false` 时返回 `None`。
pub fn build_dtcloud_context() -> Option<String> {
    if !detect_dtcloud() {
        return None;
    }
    let framework = dtcloud_base_path();
    let addons_ai = dtcloud_addons_ai_dir();
    let venv_path = framework.join(".venv");
    // plus 检测只是两次 exists()，且「装了/没装」在一次会话内不变 → 保留。
    let plus_info = build_dtcloud_plus_context().unwrap_or_default();

    Some(render_dtcloud_context(
        &framework.display().to_string(),
        &addons_ai.display().to_string(),
        &venv_path.display().to_string(),
        &plus_info,
    ))
}

/// 纯渲染：把静态骨架拼成注入 system prompt 的段落。
///
/// 与文件系统探测彻底解耦（路径全部由调用方传入），所以能在**没装 DTCloud**
/// 的机器上直接对文案做回归断言——见文件末尾的测试。
fn render_dtcloud_context(
    framework_str: &str,
    addons_ai_str: &str,
    venv_str: &str,
    plus_info: &str,
) -> String {
    format!(
        r#"## DTCloud 开发环境

- **框架路径**: {framework_str}
- **虚拟环境**: {venv_str}（所有开发/运行必须在 venv 中，禁止用系统 Python）
- **AI 模块目录**: {addons_ai_str}（AI 生成的模块放这里，与官方 addons/ 区分）
- **激活 venv**: `source {venv_str}/bin/activate`
- **启动服务**: `cd {framework_str} && source .venv/bin/activate && python3 odoo-bin --addons-path=addons,addons_ai -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud`
- **安装模块**: `python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **更新模块**: `python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **安装依赖**: `{venv_str}/bin/pip install -r requirements.txt`

### 运行时状态（按需查询，勿凭记忆假设）

模块清单、数据库与 dev server 状态**不在本快照里**——它们在会话中会变，
一律用工具实时查：

- 模块清单: `dtcloud_modules(action="list")`；按关键词找: `dtcloud_modules(action="search", keyword="关键词")`
- 模块依赖/manifest: `dtcloud_modules(action="detail", module="sale")`
- 模块暴露的模型: `dtcloud_modules(action="models", module="sale")`
- 数据库是否就绪: `dtcloud_server(action="db")`
- dev server 状态/日志: `dtcloud_server(action="status")` / `dtcloud_server(action="logs")`

**复用方式**：在新模块的 `__manifest__.py` 中声明 `'depends': ['模块名']`，即可继承该模块的模型扩展功能。创建模块时必须放在 `{addons_ai_str}` 目录下。{plus_info}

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
    )
}

#[cfg(test)]
mod tests {
    use super::render_dtcloud_context;

    fn rendered() -> String {
        render_dtcloud_context(
            "/opt/dtcloud",
            "/opt/dtcloud/addons_ai",
            "/opt/dtcloud/.venv",
            "\n### 前端框架\nplus",
        )
    }

    #[test]
    fn keeps_static_skeleton() {
        let out = rendered();
        // 路径、venv、安装/更新命令与工作流都是本次会话内不变的，必须保留。
        assert!(out.contains("/opt/dtcloud"));
        assert!(out.contains("/opt/dtcloud/addons_ai"));
        assert!(out.contains("/opt/dtcloud/.venv"));
        assert!(out.contains("开发工作流"));
        assert!(out.contains("dtcloud_validate(action=\"update\""));
        assert!(out.contains("前端框架"), "plus 检测结果是静态的，应保留");
    }

    /// 回归：模块表与数据库状态**不得**再烧进 system prompt。
    ///
    /// 它们会在会话中变化（新建模块、数据库启停），一旦固化进 prompt，模型
    /// 整个会话都在用启动时的快照做决策——这正是「agent 对不上话」的成因之一。
    #[test]
    fn volatile_state_is_not_baked_into_the_prompt() {
        let out = rendered();
        assert!(
            !out.contains("| 模块名 |"),
            "模块表不应出现在 prompt 里（会过期，应由 dtcloud_modules 实时查询）"
        );
        assert!(!out.contains("### 可复用模块"), "旧的模块表章节应已移除");
    }

    /// 移出的信息必须有工具可查，否则等于丢信息。
    #[test]
    fn points_at_live_query_tools() {
        let out = rendered();
        assert!(
            out.contains("dtcloud_server(action=\"db\")"),
            "数据库状态必须指向可按需查询的工具"
        );
        assert!(
            out.contains("dtcloud_modules(action=\"list\")"),
            "模块清单必须指向实时扫描的工具"
        );
        assert!(out.contains("按需查询"), "应显式告知模型这些状态要实时查");
    }
}
