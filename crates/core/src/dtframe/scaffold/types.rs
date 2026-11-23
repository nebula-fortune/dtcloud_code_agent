//! 脚手架的入参与产物定义。

use serde::{Deserialize, Serialize};

/// 脚手架入参。`id` 与四个审计列（`create_by`/`create_time`/`update_by`/`update_time`）
/// 由脚手架固定生成，不要在 `fields` 里声明。
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct ScaffoldSpec {
    /// 实体名（snake_case），如 `purchase_order`。
    #[serde(default)]
    pub name: String,
    /// 显示名，如“采购订单”。
    #[serde(default)]
    pub label: String,
    /// 分组名：决定文件名、路由前缀与权限前缀，默认 `business`。
    #[serde(default)]
    pub group: Option<String>,
    /// 业务字段。
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
    /// 菜单种子起始 id；缺省取三套 SQL 里现有 `sys_menu` 最大 id 之后。
    #[serde(default)]
    pub menu_id_start: Option<u32>,
    /// 菜单挂在哪个目录下，默认 4（“业务演示”，内置业务模块都在这里）。
    #[serde(default)]
    pub menu_parent_id: Option<u32>,
    /// 是否生成 CSV 导出，默认生成。
    #[serde(default)]
    pub with_export: Option<bool>,
}

/// 一个业务字段。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct FieldSpec {
    /// 列名（snake_case）。
    pub name: String,
    /// 显示名；缺省用列名。
    #[serde(default)]
    pub label: Option<String>,
    /// 类型：`string` / `text` / `integer` / `decimal` / `bool` / `date` / `datetime`。
    /// 模型更习惯写 `type`，两种键都认。
    #[serde(default = "default_kind", alias = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    /// `string` 的最大长度，默认 255。
    #[serde(default)]
    pub max_length: Option<u32>,
    /// 加唯一约束。
    #[serde(default)]
    pub unique: bool,
}

fn default_kind() -> String {
    "string".to_string()
}

/// 脚手架产物。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ScaffoldOutput {
    /// 模块名（`{group}_{name}`），也是 handler 文件名与 Rust 模块名。
    pub module: String,
    /// 已写入工作区的 handler 文件。
    pub handler_path: String,
    /// 待应用片段所在目录。
    pub snippet_dir: String,
    /// 待应用片段：每条说明“哪个文件、贴到哪个现有文件的什么位置”。
    pub snippets: Vec<Snippet>,
}

/// 一条待应用片段。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Snippet {
    /// 片段文件名（位于 `snippet_dir`）。
    pub file: String,
    /// 要应用到的现有文件（相对工作区根）。
    pub target: String,
    /// 插入位置。
    pub anchor: String,
}
