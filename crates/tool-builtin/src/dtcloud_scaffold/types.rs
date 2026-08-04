//! 参数与模型定义（serde 反序列化）。

use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Args {
    /// 模块技术名（全小写下划线，如 library_book）。
    pub(super) name: String,
    /// 模块显示名（如 图书管理）。
    #[serde(default)]
    pub(super) summary: String,
    /// 依赖模块列表（默认 ["base"]）。
    #[serde(default)]
    pub(super) depends: Vec<String>,
    /// 模型定义列表。
    pub(super) models: Vec<ModelDef>,
    /// 是否包含 mail.thread mixin（消息追踪），默认 false。
    #[serde(default)]
    pub(super) mail_thread: bool,
    /// 是否生成 DTCloud 前端代码（DTCloud-Plus），默认 false。
    #[serde(default)]
    pub(super) generate_vue: bool,
    /// 是否生成 Flutter 移动端 API 代码，默认 false。
    #[serde(default)]
    pub(super) generate_mobile_api: bool,
}

#[derive(Deserialize)]
pub(super) struct ModelDef {
    /// 模型技术名（如 library.book）。
    pub(super) name: String,
    /// 模型描述（如 图书）。
    pub(super) description: String,
    /// 字段列表。
    pub(super) fields: Vec<FieldDef>,
}

#[derive(Deserialize)]
pub(super) struct FieldDef {
    /// 字段技术名（如 name, author_id）。
    pub(super) name: String,
    /// 字段类型（Char/Text/Integer/Float/Monetary/Boolean/Date/Datetime/
    /// Selection/Many2one/One2many/Many2many/Html/Binary）。
    #[serde(rename = "type")]
    pub(super) field_type: String,
    /// 字段标签（如 书名）。
    #[serde(default)]
    pub(super) label: String,
    /// 是否必填。
    #[serde(default)]
    pub(super) required: bool,
    /// Many2one 的目标模型（如 res.partner）。
    #[serde(default)]
    pub(super) comodel: Option<String>,
    /// Selection 的选项列表（如 ["draft","done"]）。
    #[serde(default)]
    pub(super) selection: Vec<String>,
}
