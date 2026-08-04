//! DTCloud-Plus 前端（Vue）与 Flutter（Dart）移动端 API 代码生成。

use super::helpers::{comment_text, dart_str, py_str, to_pascal_case};
use super::types::ModelDef;

/// 生成 DTCloud 前端代码（页面 + API 模块），返回 (相对路径, 内容) 列表。
pub(super) fn generate_vue_files(
    module_name: &str,
    _summary: &str,
    models: &[ModelDef],
) -> Option<Vec<(String, String)>> {
    if models.is_empty() {
        return None;
    }

    let view_name = to_camel_case(module_name); // library_book → libraryBook
    let mut files = Vec::new();

    // 1. API 模块: src/api/modules/<module>.ts — 为每个模型生成 CRUD API
    let mut api_entries = Vec::new();
    for model in models {
        let mod_short = model.name.split('.').next_back().unwrap_or("model");
        let api_base = format!("/api/{}/{}", module_name.replace('_', "/"), mod_short);
        let label_raw = if model.description.is_empty() {
            mod_short.to_string()
        } else {
            model.description.clone()
        };
        // 标签用于 TS 单行注释，用 comment_text 转义防越界
        let label = comment_text(&label_raw);
        // 路由路径拼入 TS 双引号字符串，用 py_str（JSON 串）转义防注入
        let route_list = py_str(&format!("{}/list", api_base));
        let route_create = py_str(&format!("{}/create", api_base));
        let route_write = py_str(&format!("{}/write", api_base));
        let route_unlink = py_str(&format!("{}/unlink", api_base));

        api_entries.push(format!(
            r#"// 获取{label}列表
export const get{View}ListApi = (params: any) => {{
  return http.post({route_list}, params);
}};

// 创建{label}
export const create{View}Api = (params: any) => {{
  return http.post({route_create}, params);
}};

// 更新{label}
export const edit{View}Api = (params: any) => {{
  return http.post({route_write}, params);
}};

// 删除{label}
export const delete{View}Api = (id: number) => {{
  return http.post({route_unlink}, {{ id }});
}};
"#,
            View = to_pascal_case(mod_short),
            route_list = route_list,
            route_create = route_create,
            route_write = route_write,
            route_unlink = route_unlink,
            label = label,
        ));
    }
    let api_ts = format!("import http from \"@/api\";\n\n{}", api_entries.join("\n"));
    files.push((format!("src/api/modules/{module_name}.ts"), api_ts));

    // 2. 页面: src/views/<module>/index.vue — 用第一个模型的主视图
    let primary_model = &models[0];
    let columns: String = {
        let mut cols = Vec::new();
        for f in primary_model.fields.iter().take(6) {
            let label_raw = if f.label.is_empty() {
                f.name.clone()
            } else {
                f.label.clone()
            };
            // 字段名 / 标签拼入 TS 双引号字符串，用 py_str 转义防注入
            cols.push(format!(
                r#"    {{ prop: {name}, label: {label} }},"#,
                name = py_str(&f.name),
                label = py_str(&label_raw),
            ));
        }
        cols.push(
            r#"    { prop: "operation", label: "操作", width: 180, fixed: "right" },"#.to_string(),
        );
        cols.join("\n")
    };

    let vue_file = format!(
        r#"<template>
  <div class="main-box">
    <ProTable
      ref="proTable"
      :columns="columns"
      :request-api="getListApi"
    >
      <template #tableHeader>
        <el-button type="primary" :icon="CirclePlus" @click="openDrawer('新增')">新增</el-button>
      </template>
      <template #operation="scope">
        <el-button type="primary" link :icon="EditPen" @click="openDrawer('编辑', scope.row)">编辑</el-button>
        <el-button type="primary" link :icon="Delete" @click="handleDelete(scope.row)">删除</el-button>
      </template>
    </ProTable>
  </div>
</template>

<script setup lang="ts" name="{view_name}">
import {{ ref, reactive }} from "vue";
import {{ ElMessage, ElMessageBox }} from "element-plus";
import ProTable from "@/components/ProTable/index.vue";
import {{ ColumnProps }} from "@/components/ProTable/interface";
import {{ CirclePlus, Delete, EditPen }} from "@element-plus/icons-vue";
import {{ get{PascalModel}ListApi, delete{PascalModel}Api }} from "@/api/modules/{module_name}";

// ProTable 实例
const proTable = ref();

// 表格配置
const columns = reactive<ColumnProps[]>([
{columns}
]);

// 删除
const handleDelete = async (row: any) => {{
  await ElMessageBox.confirm("确认删除该记录？", "提示");
  await delete{PascalModel}Api(row.id);
  ElMessage.success("删除成功");
  proTable.value?.getTableList();
}};

// 新增/编辑弹窗（简化版，实际用 Drawer/Dialog 组件）
const openDrawer = (type: string, row?: any) => {{
  ElMessage.info(type + "功能待实现");
}};
</script>
"#,
        view_name = view_name,
        PascalModel = to_pascal_case(primary_model.name.split('.').next_back().unwrap_or("model")),
        module_name = module_name,
        columns = columns,
    );
    files.push((format!("src/views/{view_name}/index.vue"), vue_file));

    Some(files)
}

// ---------------------------------------------------------------------------
// Flutter 移动端 API 代码生成（Dart）
// ---------------------------------------------------------------------------

/// 生成 Flutter (Dart) API 客户端代码，返回 (相对路径, 内容) 列表。
pub(super) fn generate_dart_api_files(
    module_name: &str,
    summary: &str,
    models: &[ModelDef],
) -> Option<Vec<(String, String)>> {
    if models.is_empty() {
        return None;
    }

    let pascal = to_pascal_case(module_name); // LibraryBook
    let _model_dot = &models[0].name; // library.book
    let mod_short = _model_dot.split('.').next_back().unwrap_or("model");
    let api_base = format!("/api/{}/{}", module_name.replace('_', "/"), mod_short);

    let mut files = Vec::new();

    // 1. API 类: lib/common/api/<module>.dart
    // summary 用于 Dart 文档注释（///），用 comment_text 转义防越界
    let summary_doc = comment_text(summary);
    // 路由路径拼入 Dart 单引号字符串，用 dart_str 转义防注入
    let route_list = dart_str(&format!("{}/list", api_base));
    let route_create = dart_str(&format!("{}/create", api_base));
    let route_write = dart_str(&format!("{}/write", api_base));
    let route_unlink = dart_str(&format!("{}/unlink", api_base));

    let api_dart = format!(
        r#"/// {summary_doc} API
/// 自动生成——与后端 Controller JSON-RPC 接口对应。

import 'package:dio/dio.dart';
import 'package:flutter_base/common/services/ai_http.dart';
import 'package:flutter_base/global.dart';
import '../models/api/{module_name}/{module_name}_model.dart';

class {Pascal}Api {{
  static final _http = Global.getIt<AiHttp>();

  /// 获取{summary_doc}列表（分页）
  static Future<{Pascal}PageResult> list({{
    int page = 1,
    int limit = 20,
    List<dynamic>? domain,
  }}) async {{
    final res = await _http.post({route_list}, data: {{
      'page': page,
      'limit': limit,
      if (domain != null) 'domain': domain,
    }});
    return {Pascal}PageResult.fromJson(res.data ?? {{}});
  }}

  /// 创建{summary_doc}
  static Future<int> create(Map<String, dynamic> values) async {{
    final res = await _http.post({route_create}, data: values);
    return res.data?['id'] ?? 0;
  }}

  /// 更新{summary_doc}
  static Future<bool> write(int id, Map<String, dynamic> values) async {{
    values['id'] = id;
    await _http.post({route_write}, data: values);
    return true;
  }}

  /// 删除{summary_doc}
  static Future<bool> unlink(int id) async {{
    await _http.post({route_unlink}, data: {{'id': id}});
    return true;
  }}
}}
"#,
        Pascal = pascal,
        module_name = module_name,
        summary_doc = summary_doc,
        route_list = route_list,
        route_create = route_create,
        route_write = route_write,
        route_unlink = route_unlink,
    );
    files.push((format!("lib/common/api/{module_name}.dart"), api_dart));

    // 2. Model 类: lib/common/models/api/<module>/<module>_model.dart
    let fields_dart: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let dart_type = match f.field_type.as_str() {
                "Integer" | "Float" | "Monetary" => "int?",
                "Boolean" => "bool?",
                "Many2one" | "Many2oneReference" => "int?",
                _ => "String?",
            };
            lines.push(format!(
                "  final {dart_type} {name};",
                dart_type = dart_type,
                name = f.name
            ));
        }
        lines.join("\n")
    };

    let from_json: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let dart_type = match f.field_type.as_str() {
                "Integer" | "Float" | "Monetary" => "int?",
                "Boolean" => "bool?",
                "Many2one" | "Many2oneReference" => "int?",
                _ => "String?",
            };
            // 字段名拼入 Dart 单引号字符串字面量，用 dart_str 转义防注入
            let name_lit = dart_str(&f.name);
            lines.push(format!(
                "      {name}: json[{name_lit}] as {dart_type},",
                name = f.name,
                name_lit = name_lit,
                dart_type = dart_type
            ));
        }
        lines.join("\n")
    };

    let to_json: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let name_lit = dart_str(&f.name);
            lines.push(format!(
                "        {name_lit}: {name},",
                name_lit = name_lit,
                name = f.name
            ));
        }
        lines.join("\n")
    };

    let model_dart = format!(
        r#"/// {summary_doc} 数据模型
/// 自动生成。

class {Pascal}Model {{
{fields}

  {Pascal}Model({{
{constructor_args}
  }});

  factory {Pascal}Model.fromJson(Map<String, dynamic> json) {{
    return {Pascal}Model(
{from_json}
    );
  }}

  Map<String, dynamic> toJson() => {{
{to_json}
  }};
}}

/// 分页结果
class {Pascal}PageResult {{
  final List<{Pascal}Model> list;
  final int total;
  final int page;
  final int limit;

  {Pascal}PageResult({{
    required this.list,
    required this.total,
    required this.page,
    required this.limit,
  }});

  factory {Pascal}PageResult.fromJson(Map<String, dynamic> json) {{
    final rawList = json['list'] as List? ?? [];
    return {Pascal}PageResult(
      list: rawList.map((e) => {Pascal}Model.fromJson(e as Map<String, dynamic>)).toList(),
      total: json['total'] as int? ?? 0,
      page: json['page'] as int? ?? 1,
      limit: json['limit'] as int? ?? 20,
    );
  }}
}}
"#,
        Pascal = pascal,
        summary_doc = summary_doc,
        fields = fields_dart,
        constructor_args = models[0]
            .fields
            .iter()
            .map(|f| format!("    this.{name},", name = f.name))
            .collect::<Vec<_>>()
            .join("\n"),
        from_json = from_json,
        to_json = to_json,
    );
    files.push((
        format!("lib/common/models/api/{module_name}/{module_name}_model.dart"),
        model_dart,
    ));

    Some(files)
}

/// snake_case → camelCase（library_book → libraryBook）
pub(super) fn to_camel_case(s: &str) -> String {
    let mut result = String::new();
    let mut upper_next = false;
    for ch in s.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            result.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            result.push(ch);
        }
    }
    result
}
