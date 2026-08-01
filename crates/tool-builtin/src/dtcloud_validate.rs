//! `dtcloud_validate` 工具：验证 DTCloud 模块（安装/更新/测试）。
//!
//! 封装 `odoo-bin` 命令，自动处理 venv 激活、addons-path、数据库连接参数，
//! agent 无需手拼长命令。三种 action：
//! - `install` — 安装模块到数据库（首次加载）
//! - `update`  — 更新模块（开发时最常用）
//! - `test`    — 运行模块单元测试

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::{CoreError, Result};
use serde::Deserialize;
use std::process::Stdio;
use tokio::process::Command;

/// DTCloud 模块验证工具。
pub struct DtcloudValidate;

impl DtcloudValidate {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtcloudValidate {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 操作类型：install / update / test
    action: String,
    /// 模块技术名（如 library_book）。
    module: String,
    /// 数据库名（可选，默认从 dtcloud.conf 读取）。
    #[serde(default)]
    database: Option<String>,
}

#[async_trait::async_trait]
impl dtcloud_code_core::tool::Tool for DtcloudValidate {
    fn name(&self) -> &str {
        "dtcloud_validate"
    }

    fn description(&self) -> &str {
        "Validate a DTCloud module by installing/updating/testing it via odoo-bin. \
         Actions: `install` (first-time load into DB), `update` (reload after edits), \
         `test` (run module unit tests). Automatically handles venv activation, \
         addons-path, and database connection — no need to construct the command manually."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["install", "update", "test"],
                    "description": "install = first-time load; update = reload after edits; test = run tests"
                },
                "module": {
                    "type": "string",
                    "description": "Module technical name (e.g. library_book)"
                },
                "database": {
                    "type": "string",
                    "description": "Database name (optional, defaults to dtcloud.conf value)"
                }
            },
            "required": ["action", "module"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        // 检测 DTCloud 框架
        if !dtcloud::detect_dtcloud() {
            return Err(CoreError::ToolError(
                "DTCloud framework not installed. Run `dtcode init dtcloud` first.".into(),
            ));
        }

        let framework = dtcloud::dtcloud_base_path();
        let venv_python = framework.join(".venv").join("bin").join("python");

        // 读取数据库配置
        let db_name = match args.database {
            Some(d) => d,
            None => read_db_name()
                .await
                .unwrap_or_else(|| "dtcloud_dev".to_string()),
        };

        // 构造 odoo-bin 参数
        let addons_path = "addons,addons_ai";
        let odoo_bin = framework.join("odoo-bin");

        let (flag, label) = match args.action.as_str() {
            "install" => ("-i", "安装"),
            "update" => ("-u", "更新"),
            "test" => ("-u", "测试"), // test 也是 -u 但带 --test-enable
            other => {
                return Err(CoreError::ToolError(format!(
                    "unknown action '{other}'. Use: install, update, test"
                )));
            }
        };

        // 检查模块是否存在
        let module_path = framework.join("addons_ai").join(&args.module);
        if !tokio::fs::try_exists(module_path.join("__manifest__.py"))
            .await
            .unwrap_or(false)
        {
            let module_path_official = framework.join("addons").join(&args.module);
            if !tokio::fs::try_exists(module_path_official.join("__manifest__.py"))
                .await
                .unwrap_or(false)
            {
                return Err(CoreError::ToolError(format!(
                    "模块 '{}' 不存在于 addons/ 或 addons_ai/ 中",
                    args.module
                )));
            }
        }

        // manifest 语法预检（用 venv 的 python 解析，避免直接跑 odoo-bin 后才报错）
        // DTCloud 的 manifest 是 Python dict，用 ast.parse 检查语法。
        let manifest_path = module_path.join("__manifest__.py");
        if tokio::fs::try_exists(&manifest_path).await.unwrap_or(false) {
            // 通过环境变量传入路径，避免路径含单引号时破坏 Python 字面量（命令注入）
            let check = Command::new(&venv_python)
                .arg("-c")
                .arg("import ast, os; ast.parse(open(os.environ['DT_MANIFEST']).read()); print('OK')")
                .env("DT_MANIFEST", &manifest_path)
                .output()
                .await;
            if let Ok(out) = check {
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    return Err(CoreError::ToolError(format!(
                        "manifest 语法错误，请修复后再试:\n\n{err}"
                    )));
                }
            }
        }

        // ── v18 静态预检：在昂贵的 odoo-bin 之前快速捕获常见错误 ──
        let mut warnings = Vec::new();
        let mut errors = Vec::new();

        // 扫描所有 .py 文件：检查 from odoo import
        let mut py_walker = tokio::fs::read_dir(&module_path).await;
        if let Ok(mut entries) = py_walker {
            // 递归收集 .py 文件（只扫一层子目录）
            let mut py_files = Vec::new();
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "py") {
                    py_files.push(path);
                } else if path.is_dir() {
                    if let Ok(mut sub) = tokio::fs::read_dir(&path).await {
                        while let Ok(Some(sub_entry)) = sub.next_entry().await {
                            let sp = sub_entry.path();
                            if sp.extension().map_or(false, |e| e == "py") {
                                py_files.push(sp);
                            }
                        }
                    }
                }
            }
            for pf in &py_files {
                if let Ok(content) = tokio::fs::read_to_string(pf).await {
                    if content.contains("from odoo import") || content.contains("import odoo") {
                        let fname = pf.file_name().map_or("?".to_string(), |n| n.to_string_lossy().into_owned());
                        errors.push(format!(
                            "❌ {fname}: 使用了 `from odoo import` — DTCloud 必须用 `from dtcloud import`"
                        ));
                    }
                }
            }
        }

        // 扫描所有 .xml 文件：检查 <odoo>/<openerp> 根标签、<tree> 视图
        let xml_dirs = ["views", "data", "security", "wizard", "report"];
        for xml_dir in &xml_dirs {
            let xml_path = module_path.join(xml_dir);
            if let Ok(mut entries) = tokio::fs::read_dir(&xml_path).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let path = entry.path();
                    if path.extension().map_or(false, |e| e == "xml") {
                        if let Ok(content) = tokio::fs::read_to_string(&path).await {
                            let fname = path
                                .file_name()
                                .map_or("?".to_string(), |n| n.to_string_lossy().into_owned());
                            // 检查 <odoo> 或 <openerp> 根标签
                            if content.contains("<odoo>") || content.contains("<openerp") {
                                errors.push(format!(
                                    "❌ {xml_dir}/{fname}: XML 根标签必须用 <dtcloud>（不能用 <odoo> 或 <openerp>）"
                                ));
                            }
                            // 检查 <tree> 视图标签（v17+ 已重命名为 <list>）
                            if content.contains("<tree>") || content.contains("<tree ") {
                                warnings.push(format!(
                                    "⚠️  {xml_dir}/{fname}: <tree> 在 DTCloud v18 中已重命名为 <list>"
                                ));
                            }
                            // 检查 view_mode 中的 tree
                            if content.contains("tree,form") || content.contains("tree,") {
                                warnings.push(format!(
                                    "⚠️  {xml_dir}/{fname}: view_mode 中的 'tree' 应改为 'list'"
                                ));
                            }
                            // 检查 states= 属性（v17+ 已废弃）
                            if content.contains("states=\"") {
                                warnings.push(format!(
                                    "⚠️  {xml_dir}/{fname}: states= 属性在 v17+ 已废弃，请用 invisible/readonly 替代"
                                ));
                            }
                        }
                    }
                }
            }
        }

        // 如果有硬错误，直接返回（不跑 odoo-bin）
        if !errors.is_empty() {
            let mut msg = String::from("静态预检失败，请修复以下问题：\n\n");
            msg.push_str(&errors.join("\n"));
            if !warnings.is_empty() {
                msg.push_str("\n\n⚠️ 警告：\n");
                msg.push_str(&warnings.join("\n"));
            }
            return Err(CoreError::ToolError(msg));
        }

        // 检测 dev server 是否在运行（--dev=reload 模式的热重载不能替代 -u）
        // 说明：--dev=reload 只重载 Python 模块代码，不修改数据库表结构。
        // 当模型字段变更、depends 变更、新增模块时，必须用 -u（update）或 -i（install）
        // 才能让数据库 schema 同步。
        let server_pid_file = framework.join(".dtcode-server.pid");
        let server_running = is_server_running(&server_pid_file).await;

        // 构建命令参数
        let mut cmd_args = vec![
            odoo_bin.to_string_lossy().to_string(),
            "-d".to_string(),
            db_name.clone(),
            flag.to_string(),
            args.module.clone(),
            "--addons-path".to_string(),
            addons_path.to_string(),
            "--stop-after-init".to_string(),
            "--db_host".to_string(),
            "127.0.0.1".to_string(),
            "--db_user".to_string(),
            "dtcloud".to_string(),
            "--db_password".to_string(),
            "dtcloud".to_string(),
        ];

        if args.action == "test" {
            cmd_args.push("--test-enable".to_string());
            cmd_args.push("--log-level".to_string());
            cmd_args.push("test".to_string());
        }

        // 执行命令（用 venv 的 python，不依赖 shell activate）
        // 超时保护：install/update 可能因数据库锁、依赖下载等卡死，
        // 300 秒足够完成绝大多数模块操作，超时后返回已捕获的输出。
        let validate_future = Command::new(&venv_python)
            .args(&cmd_args)
            .current_dir(&framework)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();

        let output = match tokio::time::timeout(
            tokio::time::Duration::from_secs(300),
            validate_future,
        )
        .await
        {
            Ok(result) => {
                result.map_err(|e| CoreError::ToolError(format!("执行 odoo-bin 失败: {e}")))?
            }
            Err(_) => {
                return Err(CoreError::ToolError(
                    "模块安装/更新超时（300秒），可能原因: 数据库锁、网络下载依赖、死循环。\n\
                     建议: 检查 PostgreSQL 是否正常运行，或增加 max_steps 后重试。"
                        .into(),
                ));
            }
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let combined = if stderr.is_empty() {
            stdout.to_string()
        } else {
            format!("{stdout}\n{stderr}")
        };

        // 截取输出（避免超长）
        let result: String = combined.chars().take(5000).collect();
        let success = output.status.success();

        if success {
            // 检查输出中是否有错误关键词（odoo 有时 exit 0 但实际有 error）
            let lower = result.to_lowercase();
            let has_error = lower.contains("traceback (most recent call last)")
                || lower.contains("operationalerror")
                || lower.contains("psycopg2.errors");

            // 追加 server 运行状态提示
            let server_hint = if server_running {
                "\n\n💡 dev server 正在运行（--dev=reload）。Python 代码修改会自动生效。\n\
                 如果修改了模型字段/depends，上面的 update 已经更新了数据库 schema，\n\
                 server 会在下次请求时自动加载最新代码。"
            } else {
                "\n\n💡 dev server 未运行。如需启动热重载开发服务器:\n\
                 `dtcloud_server(action=\"start\")`"
            };

            if has_error {
                Ok(format!("⚠ {label}模块 '{}' 时出现错误（exit 0 但输出含 traceback）:\n\n{result}{server_hint}", args.module))
            } else {
                Ok(format!(
                    "✅ 模块 '{}' {label}成功\n\n{result}{server_hint}",
                    args.module
                ))
            }
        } else {
            Ok(format!(
                "❌ 模块 '{}' {label}失败 (exit code: {}):\n\n{result}",
                args.module,
                output.status.code().unwrap_or(-1)
            ))
        }
    }
}

/// 检测 dev server PID 文件指向的进程是否还活着。
async fn is_server_running(pid_file: &std::path::Path) -> bool {
    let pid_str = match tokio::fs::read_to_string(pid_file).await {
        Ok(s) => s,
        Err(_) => return false,
    };
    let pid: u32 = match pid_str.trim().parse() {
        Ok(p) => p,
        Err(_) => return false,
    };
    if tokio::fs::try_exists(format!("/proc/{pid}"))
        .await
        .unwrap_or(false)
    {
        return true;
    }
    // macOS/其他: kill -0 兜底
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 从 dtcloud.conf 读取数据库名。
async fn read_db_name() -> Option<String> {
    let conf = tokio::fs::read_to_string(dtcloud::dtcloud_base_path().join("dtcloud.conf"))
        .await
        .ok()?;
    for line in conf.lines() {
        let line = line.trim();
        if let Some((key, val)) = line.split_once('=') {
            if key.trim() == "db_name" {
                let v = val.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}
