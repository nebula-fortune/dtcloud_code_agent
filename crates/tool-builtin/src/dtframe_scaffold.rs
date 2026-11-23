//! `dtframe_scaffold` 工具：一次性生成 dtadmin 业务模块骨架。
//!
//! dtadmin 没有扩展机制，一个业务模块 = 1 个新文件 + 4 处对现有文件的插入。本工具只写
//! 新文件（handler）和片段包，不碰 lib.rs / app.rs / static/app.js / sql/*：那四处的
//! 插入点需要判断（例如建表 DDL 必须在“种子数据”标记之前），由 agent 按片段包里的
//! STEPS.md 用 edit_file 完成，再用 `dtframe_validate` 校验。
//! 生成器本体在 `dtcloud_code_core::dtframe::scaffold`，Desktop 面板与 `dtcode init` 共用。

use crate::dtframe_common::require_checkout;
use dtcloud_code_core::dtframe::{generate, ScaffoldOutput, ScaffoldSpec};
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;

/// dtadmin 业务模块骨架生成工具。
pub struct DtframeScaffold;

impl DtframeScaffold {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtframeScaffold {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl Tool for DtframeScaffold {
    fn name(&self) -> &str {
        "dtframe_scaffold"
    }

    fn description(&self) -> &str {
        "Generate a dtadmin business module inside a dt_frame workspace checkout. \
         Writes ONE new file — crates/dtadmin/src/{group}_{name}.rs with list/get/add/edit/delete \
         (validated input, record rules, chatter, WS notice) and an optional CSV export — plus a \
         snippet pack for the four existing files it must not edit itself: the lib.rs module \
         declaration, the app.rs route block, the static/app.js makeCrud page, and CREATE TABLE \
         + sys_menu seeds for SQLite/MySQL/PostgreSQL. Read the pack's STEPS.md, apply each \
         snippet with edit_file, then run dtframe_validate(action=\"check\")."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Entity name in snake_case, e.g. purchase_order. File, Rust module and table become {group}_{name}."
                },
                "label": {
                    "type": "string",
                    "description": "Display name, e.g. 采购订单"
                },
                "fields": {
                    "type": "array",
                    "description": "Business columns. id and the four audit columns (create_by/create_time/update_by/update_time) are generated automatically.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "description": "Column name in snake_case"},
                            "label": {"type": "string", "description": "Display name; defaults to name"},
                            "type": {
                                "type": "string",
                                "enum": ["string", "text", "integer", "decimal", "bool", "date", "datetime"],
                                "description": "Column type (default: string)"
                            },
                            "required": {"type": "boolean"},
                            "max_length": {"type": "integer", "description": "For string: max length (default 255)"},
                            "unique": {"type": "boolean", "description": "Add a UNIQUE constraint"}
                        },
                        "required": ["name"]
                    }
                },
                "group": {
                    "type": "string",
                    "description": "Group used in file, route and permission prefixes (default: business)"
                },
                "menu_id_start": {
                    "type": "integer",
                    "description": "First sys_menu seed id; default: next free decade after existing seeds"
                },
                "menu_parent_id": {
                    "type": "integer",
                    "description": "Parent menu id (default: 4, 业务演示)"
                },
                "with_export": {
                    "type": "boolean",
                    "description": "Generate a CSV export endpoint (default: true)"
                }
            },
            "required": ["name"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let spec: ScaffoldSpec = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        if spec.name.trim().is_empty() {
            return Err(CoreError::ToolError(
                "需要参数 `name`（实体名，snake_case，如 purchase_order）".into(),
            ));
        }
        tokio::task::spawn_blocking(move || {
            require_checkout().and_then(|ws| {
                generate(&ws, &spec).map_err(|e| CoreError::ToolError(e.to_string()))
            })
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("后台任务失败: {e}")))?
        .map(|output| format_output(&output))
    }
}

fn format_output(out: &ScaffoldOutput) -> String {
    let mut s = format!(
        "✅ 业务模块 `{}` 的骨架已生成\n\n新文件（已写入工作区）：\n  📄 {}\n\n",
        out.module, out.handler_path
    );
    s.push_str(&format!(
        "待应用片段（{} 个，位于 {}）——改的都是现有文件，工具不代劳：\n",
        out.snippets.len(),
        out.snippet_dir
    ));
    for (i, snippet) in out.snippets.iter().enumerate() {
        s.push_str(&format!(
            "  {}. {} → {}（{}）\n",
            i + 1,
            snippet.file,
            snippet.target,
            snippet.anchor
        ));
    }
    s.push_str(&format!(
        "\n下一步：\n\
         1. 读 {}/STEPS.md，逐个 read_file 片段后用 edit_file 插入\n\
         2. cargo fmt -p dtadmin，然后 dtframe_validate(action=\"check\")\n\
         3. 改了 static/* 或 sql/* 之后必须 dtframe_server(action=\"restart\")\n",
        out.snippet_dir
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::dtframe::Snippet;

    fn sample_output() -> ScaffoldOutput {
        ScaffoldOutput {
            module: "business_purchase_order".to_string(),
            handler_path: "/ws/crates/dtadmin/src/business_purchase_order.rs".to_string(),
            snippet_dir: "/home/u/.dtcloud-code/dtframe-scaffold/business_purchase_order"
                .to_string(),
            snippets: vec![
                Snippet {
                    file: "lib_rs.txt".to_string(),
                    target: "crates/dtadmin/src/lib.rs".to_string(),
                    anchor: "pub mod 声明区，按字母序".to_string(),
                },
                Snippet {
                    file: "app_rs.txt".to_string(),
                    target: "crates/dtadmin/src/app.rs".to_string(),
                    anchor: "AdminApp::server() 内，现有业务路由之后".to_string(),
                },
            ],
        }
    }

    #[test]
    fn schema_exposes_the_same_inputs_as_the_generator() {
        let t = DtframeScaffold::new();
        assert!(!t.read_only());
        let s = t.schema();
        assert_eq!(s["required"], serde_json::json!(["name"]));
        let props = s["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("properties"));
        for key in [
            "name",
            "label",
            "fields",
            "group",
            "menu_id_start",
            "menu_parent_id",
            "with_export",
        ] {
            assert!(props.contains_key(key), "schema missing {key}");
        }
        let field_props = &props["fields"]["items"]["properties"];
        for key in ["name", "label", "type", "required", "max_length", "unique"] {
            assert!(field_props.get(key).is_some(), "field schema missing {key}");
        }
    }

    #[test]
    fn args_accept_type_as_the_field_kind() {
        let spec: ScaffoldSpec = serde_json::from_value(serde_json::json!({
            "name": "purchase_order",
            "fields": [{"name": "amount", "type": "decimal", "label": "金额"}]
        }))
        .unwrap();
        assert_eq!(spec.name, "purchase_order");
        assert_eq!(spec.fields[0].kind, "decimal");
        assert_eq!(spec.fields[0].label.as_deref(), Some("金额"));
        // 缺省值：分组 business、生成导出。
        assert_eq!(spec.group, None);
        assert_eq!(spec.with_export, None);
    }

    #[tokio::test]
    async fn missing_name_is_rejected_before_touching_disk() {
        let err = DtframeScaffold::new()
            .execute(serde_json::json!({"fields": []}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("`name`"), "{err}");
    }

    #[tokio::test]
    async fn gate_reports_when_outside_a_workspace() {
        // 测试进程不在 dt_frame 工作区：不写任何文件，直接指明下一步。
        let err = DtframeScaffold::new()
            .execute(serde_json::json!({"name": "purchase_order"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("不是 dt_frame 工作区"), "{err}");
    }

    #[test]
    fn output_separates_the_new_file_from_the_snippets_to_apply() {
        let out = format_output(&sample_output());
        assert!(out.contains("业务模块 `business_purchase_order` 的骨架已生成"));
        assert!(out.contains("📄 /ws/crates/dtadmin/src/business_purchase_order.rs"));
        assert!(out.contains("待应用片段（2 个"));
        assert!(
            out.contains("1. lib_rs.txt → crates/dtadmin/src/lib.rs（pub mod 声明区，按字母序）")
        );
        assert!(out.contains("2. app_rs.txt → crates/dtadmin/src/app.rs"));
        assert!(out.contains("STEPS.md"));
        assert!(out.contains("dtframe_validate(action=\"check\")"));
    }
}
