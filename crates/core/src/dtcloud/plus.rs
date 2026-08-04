//! DTCloud-Plus 前端框架集成（检测 / 克隆 / 上下文注入）。

use std::path::PathBuf;
use std::process::Command;

use super::dtcloud_code_dir_required;

/// DTCloud-Plus 前端框架仓库地址。
const DTCLOUD_PLUS_REPO: &str = "https://gitee.com/dtcloud360/DTCloud-Plus.git";

/// DTCloud-Plus 默认安装目录名（位于 `~/.dtcloud-code/` 下）。
const DTCLOUD_PLUS_DIR: &str = "dtcloud-plus";

/// DTCloud-Plus 前端框架路径：`~/.dtcloud-code/dtcloud-plus/`
pub fn dtcloud_plus_path() -> PathBuf {
    dtcloud_code_dir_required().join(DTCLOUD_PLUS_DIR)
}

/// 检测 DTCloud-Plus 前端框架是否已安装。
///
/// 通过检查 `package.json` 和 `src/` 目录是否存在来判断。
pub fn detect_dtcloud_plus() -> bool {
    let path = dtcloud_plus_path();
    path.join("package.json").exists() && path.join("src").exists()
}

/// 检测用户是否可能需要 DTCloud-Plus 前端。
///
/// 当用户提到"前端"、"界面"、"页面"、"Vue" 等关键词时返回 true。
pub fn is_dtcloud_plus_intent(text: &str) -> bool {
    let lower = text.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "前端",
        "界面",
        "页面",
        "vue",
        "element-plus",
        "element plus",
        "dtcloud-plus",
        "dtcloud plus",
        "管理后台",
        "dashboard",
        "列表页",
        "表单页",
        "可视化",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 克隆 DTCloud-Plus 前端框架到 `~/.dtcloud-code/dtcloud-plus/`。
pub fn clone_dtcloud_plus() -> Result<(), String> {
    let target = dtcloud_plus_path();
    if target.exists() {
        eprintln!("📦 DTCloud-Plus 已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = Command::new("git")
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有代码。");
        }
        return Ok(());
    }

    eprintln!("📦 正在克隆 DTCloud-Plus 前端框架...");
    eprintln!("   来源: {DTCLOUD_PLUS_REPO}");
    eprintln!("   目标: {}", target.display());

    std::fs::create_dir_all(dtcloud_code_dir_required())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            DTCLOUD_PLUS_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆 DTCloud-Plus 失败。请检查网络连接后重试。\n   git clone {DTCLOUD_PLUS_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ DTCloud-Plus 克隆完成");
    eprintln!("   安装依赖: cd {} && npm install", target.display());
    Ok(())
}

/// 构建 DTCloud-Plus 前端上下文（注入 system prompt）。
///
/// 检测到 DTCloud-Plus 时返回前端开发规范上下文，包含：
/// - 框架路径、技术栈
/// - 页面生成位置约定（src/views/模块名/）
/// - API 模块位置（src/api/modules/）
/// - 路由注册方式
/// - DTCloud 后端对接约定
///
/// 未安装时返回 None。
pub fn build_dtcloud_plus_context() -> Option<String> {
    if !detect_dtcloud_plus() {
        return None;
    }

    let plus_str = dtcloud_plus_path().display().to_string();

    // 用 push_str 拼接而非 format!，避免 Vue/TS 代码中的花括号与
    // format! 的插值语法冲突。
    let mut out = String::new();
    out.push_str("\n## DTCloud-Plus 前端框架（已接入）\n\n");
    out.push_str(&format!("- **框架路径**: {plus_str}\n"));
    out.push_str("- **技术栈**: DTCloud + TypeScript + Element Plus + Pinia + Vite\n");
    out.push_str(&format!(
        "- **启动开发服务器**: `cd {plus_str} && npm run dev`\n"
    ));
    out.push_str(&format!(
        "- **构建生产版本**: `cd {plus_str} && npm run build:pro`\n"
    ));
    out.push_str("\n### 前端页面开发规范\n\n");
    out.push_str("创建 DTCloud 模块的前端页面时，同时在 DTCloud-Plus 中生成 DTCloud 代码：\n\n");
    out.push_str(
        "1. **页面位置**: `src/views/<模块名>/index.vue`（如 `src/views/libraryBook/index.vue`）\n",
    );
    out.push_str(
        "2. **API 模块**: `src/api/modules/<模块名>.ts`（如 `src/api/modules/libraryBook.ts`）\n",
    );
    out.push_str("3. **类型定义**: `src/api/interface/index.ts` 中追加命名空间\n\n");
    out.push_str("### DTCloud 组件规范（Composition API + `<script setup>`）\n\n");
    out.push_str("```vue\n");
    out.push_str("<template>\n");
    out.push_str("  <div class=\"main-box\">\n");
    out.push_str(
        "    <ProTable ref=\"proTable\" :columns=\"columns\" :request-api=\"getListApi\">\n",
    );
    out.push_str("      <template #tableHeader>\n");
    out.push_str("        <el-button type=\"primary\" :icon=\"CirclePlus\">新增</el-button>\n");
    out.push_str("      </template>\n");
    out.push_str("      <template #operation=\"scope\">\n");
    out.push_str("        <el-button type=\"primary\" link :icon=\"EditPen\">编辑</el-button>\n");
    out.push_str("        <el-button type=\"primary\" link :icon=\"Delete\">删除</el-button>\n");
    out.push_str("      </template>\n");
    out.push_str("    </ProTable>\n");
    out.push_str("  </div>\n");
    out.push_str("</template>\n\n");
    out.push_str("<script setup lang=\"ts\" name=\"moduleName\">\n");
    out.push_str("import { reactive } from \"vue\";\n");
    out.push_str("import ProTable from \"@/components/ProTable/index.vue\";\n");
    out.push_str("import { ColumnProps } from \"@/components/ProTable/interface\";\n");
    out.push_str("import { CirclePlus, Delete, EditPen } from \"@element-plus/icons-vue\";\n");
    out.push_str("import { getListApi, deleteApi } from \"@/api/modules/moduleName\";\n\n");
    out.push_str("const columns = reactive<ColumnProps[]>([\n");
    out.push_str("  { type: \"index\", label: \"#\", width: 80 },\n");
    out.push_str("  { prop: \"name\", label: \"名称\", width: 200 },\n");
    out.push_str("  { prop: \"operation\", label: \"操作\", width: 180, fixed: \"right\" },\n");
    out.push_str("]);\n");
    out.push_str("</script>\n");
    out.push_str("```\n\n");
    out.push_str("### API 模块规范（src/api/modules/模块名.ts）\n\n");
    out.push_str("```typescript\n");
    out.push_str("import http from \"@/api\";\n\n");
    out.push_str(
        "export const getListApi = (params) => http.get(\"/dtcloud/model/search\", params);\n",
    );
    out.push_str(
        "export const createApi = (params) => http.post(\"/dtcloud/model/create\", params);\n",
    );
    out.push_str(
        "export const deleteApi = (params) => http.post(\"/dtcloud/model/unlink\", params);\n",
    );
    out.push_str("```\n\n");
    out.push_str("### DTCloud 后端 JSON-RPC 对接\n\n");
    out.push_str("DTCloud 后端 API 走 JSON-RPC 协议，前端通过封装的 axios 调用：\n");
    out.push_str("- **URL 格式**: `/dtcloud/dataset/call_kw`（JSON-RPC）\n");
    out.push_str("- **认证**: `X-Openerp-Session-Id` header\n");

    Some(out)
}
