//! 注入 system prompt 的 dt_frame 工作区上下文。

use std::path::Path;

use super::{current_workspace, detect_dtframe, dtframe_base_path, DtFrameWorkspace};

/// 构建注入 system prompt 的 dt_frame 上下文。
///
/// 当前目录在 dt_frame 工作区内时返回约定速记与工具入口，否则 `None`。
/// 含同步文件 IO（向上找工作区根），异步调用方经 `spawn_blocking` 调用。
pub fn build_dtframe_context() -> Option<String> {
    let workspace = current_workspace()?;
    let reference = detect_dtframe().then(dtframe_base_path);
    Some(render_context(&workspace, reference.as_deref()))
}

/// [`build_dtframe_context`] 的纯函数部分：只认已解析好的工作区。
pub(crate) fn render_context(workspace: &DtFrameWorkspace, reference: Option<&Path>) -> String {
    let root = workspace.root.display();
    let version = workspace.version.as_deref().unwrap_or("未知");

    let mut out = String::new();
    out.push_str("## dt_frame 开发环境（已检测到工作区）\n\n");
    out.push_str(&format!("- **工作区**: {root}（版本 {version}）\n"));
    match workspace.dtadmin_dir.as_deref() {
        Some(dir) => out.push_str(&format!(
            "- **业务后台 crate**: {}（业务功能直接写在这个 crate 内，没有插件/扩展机制）\n",
            dir.display()
        )),
        None => out.push_str(
            "- **业务代码位置**: 当前项目通过依赖引入 dt_frame。dtadmin 没有扩展机制，\
             新业务模块要写在 dt_frame 工作区检出的 `crates/dtadmin` 内\
             （`dtcode new dtframe <name>` 新建）\n",
        ),
    }
    out.push_str(
        "- **技术栈**: Rust + dthttp（手写 HTTP 服务）+ dtdb（链式 ORM）+ 内置单页 UI（编译期嵌入）\n",
    );
    if let Some(path) = reference {
        out.push_str(&format!(
            "- **上游参考源码**: {}（`dtcode update dtframe` 更新；约定以工作区内的文档为准）\n",
            path.display()
        ));
    }

    out.push_str("\n### 必须遵守的约定\n\n");
    for rule in [
        "handler 写库统一 `crate::web::m(db, table)`；测试直连 db 时记得 `.camel_cols(true)`，`where_eq` 用 snake_case 列名",
        "路由：具体路径必须注册在 `:id` 参数路由之前",
        "`fail()` 返回 HTTP 200 + JSON `{\"code\":500}`——测试断言查 JSON 的 code，不是 HTTP 状态码",
        "分页默认值用 `if <= 0` 给默认值，不要 clamp",
        "写操作入口用 `#[derive(Validate)]` 校验，调用 `.validate()` 前 `use dtvalid::Validate as _;`",
        "前端 `static/style.css` 颜色用 `var(--xxx)` 主题变量；`static/*` 编译期嵌入，改完必须重启联调服务",
        "这是 Rust 项目：不要套用 DTCloud/Odoo 的 Python、ORM、XML 约定",
    ] {
        out.push_str(rule);
        out.push('\n');
    }

    out.push_str("\n### 开发工作流（推荐顺序）\n\n");
    out.push_str(
        "1. **查看现有模块与 crate**: `dtframe_modules(action=\"list\")`；查 crate 用 `dtframe_modules(action=\"crates\")`\n",
    );
    out.push_str(
        "2. **生成业务模块骨架**: `dtframe_scaffold(name=\"...\", label=\"...\", fields=[...])`\n",
    );
    out.push_str(
        "3. **应用生成的片段**: `lib.rs` 声明模块；路由块进 `app.rs`；页面进 `static/app.js`；\
         建表与菜单种子进 `sql/init*.sql` 三套（建表必须在“种子数据”标记之前）\n",
    );
    out.push_str(
        "4. **校验**: `dtframe_validate(action=\"check\")`；改了 `static/*` 或 `sql/*` 后 `dtframe_server(action=\"restart\")`\n",
    );
    out.push_str(
        "5. **联调**: `dtframe_server(action=\"start\")`（独立 `target-ui` 目录，不锁工作区构建）\n",
    );
    out.push_str(
        "6. **测试**: `dtframe_validate(action=\"test\")`；提交前全量 `cargo test --workspace` 跑两遍\n",
    );
    out.push_str("7. **结束**: `dtframe_server(action=\"stop\")`\n");
    out.push_str("\n详细流程、代码模板与踩坑清单见内置技能 `dtframe-module`（联调服务 `dtframe-server`，环境搭建 `dtframe-setup`）。以仓库内的 `AGENTS.md`、`docs/dev-guide.md`、`README.md` 为权威来源。\n");

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn workspace(dtadmin: Option<&str>) -> DtFrameWorkspace {
        DtFrameWorkspace {
            root: PathBuf::from("/ws/dt_frame"),
            version: Some("0.2.1".to_string()),
            dtadmin_dir: dtadmin.map(PathBuf::from),
        }
    }

    #[test]
    fn checkout_context_carries_rules_and_tool_entry_points() {
        let ctx = render_context(
            &workspace(Some("/ws/dt_frame/crates/dtadmin")),
            Some(Path::new("/home/u/.dtcloud-code/dtframe")),
        );
        assert!(ctx.starts_with("## dt_frame 开发环境"));
        assert!(ctx.contains("/ws/dt_frame（版本 0.2.1）"));
        assert!(ctx.contains("/ws/dt_frame/crates/dtadmin"));
        assert!(ctx.contains("dtcode update dtframe"));
        // 五条最容易踩的约定必须在场。
        for rule in [
            "m(db, table)",
            "camel_cols(true)",
            ":id",
            "{\"code\":500}",
            "#[derive(Validate)]",
            "var(--xxx)",
        ] {
            assert!(ctx.contains(rule), "missing rule: {rule}");
        }
        // 工具入口与权威来源。
        for entry in [
            "dtframe_modules(",
            "dtframe_scaffold(",
            "dtframe_validate(",
            "dtframe_server(",
            "dtframe-module",
            "docs/dev-guide.md",
        ] {
            assert!(ctx.contains(entry), "missing entry: {entry}");
        }
    }

    #[test]
    fn downstream_context_points_back_to_a_checkout_and_omits_reference() {
        let ctx = render_context(&workspace(None), None);
        assert!(ctx.contains("dtcode new dtframe <name>"));
        assert!(!ctx.contains("上游参考源码"));
        // 没有版本时不留空白括号。
        let unknown = render_context(
            &DtFrameWorkspace {
                version: None,
                ..workspace(Some("x"))
            },
            None,
        );
        assert!(unknown.contains("版本 未知"));
    }
}
