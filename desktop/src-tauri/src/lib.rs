//! DTCloud Code Agent 桌面版 — Tauri 后端入口。

mod commands;

use commands::{AppState, SoloState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .manage(AppState::default())
        .manage(SoloState::default())
        .invoke_handler(tauri::generate_handler![
            // 文件操作
            commands::list_directory,
            commands::read_file,
            commands::write_file,
            commands::delete_file,
            commands::rename_file,
            commands::search_files,
            commands::get_project_path,
            // AI 聊天
            commands::chat_send,
            commands::chat_cancel,
            commands::chat_history,
            // 模型配置
            commands::get_model_config,
            commands::set_model_config,
            commands::switch_model,
            // 集成终端
            commands::terminal_create,
            commands::terminal_write,
            commands::terminal_resize,
            commands::terminal_kill,
            // Git
            commands::git_info,
            commands::git_status,
            commands::git_diff,
            commands::git_commit,
            // SOLO 模式
            commands::solo_start,
            commands::solo_confirm,
            commands::solo_cancel,
            // 代码补全
            commands::code_completion,
            // 智能代码审查
            commands::code_review,
            // 需求规格生成
            commands::spec_generate,
            // 代码索引
            commands::build_index,
            commands::search_symbols,
            // 调试器
            commands::debug_start_python,
            commands::debug_run_tests,
            // 全局搜索
            commands::global_search,
            // Agent 管理
            commands::list_agents,
            commands::create_agent,
            commands::delete_agent,
            // 子智能体
            commands::subagent_run,
            commands::list_subagents,
            // Skills
            commands::list_skills,
            commands::create_skill,
            commands::delete_skill,
            // Rules
            commands::list_rules,
            commands::save_rule,
            commands::create_rule,
            commands::delete_rule,
            // Memories
            commands::list_memories,
            commands::set_memory,
            commands::delete_memory,
            // MCP Server
            commands::list_mcp_servers,
            commands::install_mcp_server,
            commands::uninstall_mcp_server,
            // 多任务并行
            commands::task_create,
            commands::list_tasks,
            commands::delete_task,
            // Figma 设计还原
            commands::figma_to_code,
            // SSH 远程开发
            commands::ssh_test,
            commands::ssh_exec,
            commands::ssh_save,
            commands::ssh_delete,
            commands::ssh_list,
            // DTCloud 专属
            commands::dtcloud_create_module,
            commands::dtcloud_delete_module,
            commands::dtcloud_list_modules,
            commands::dtcloud_parse_manifest,
            // DTCloud 环境初始化（前端 setup 向导调用）
            commands::check_dtcloud_environment,
            commands::setup_dtcloud_database,
            commands::setup_dtcloud_framework,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
