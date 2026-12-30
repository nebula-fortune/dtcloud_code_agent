//! DTCode 桌面版 — Tauri 后端入口。

mod commands;

use commands::{AppState, SoloState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        // 自更新插件（仅桌面端：Linux / Windows / macOS）
        // mobile 平台（Android / iOS）走应用商店通道，不编译此插件。
        .setup(|app| {
            // 启动时恢复上次打开的项目路径（在 desktop/mobile 都执行，
            // 实际写入只在 set_project_path 时发生）。
            commands::restore_last_project_path();
            // 事件信封要标注会话 id（前端按会话路由），信封在序列化时统一注入，
            // 因此这里只需把唯一的 AppHandle 记下来。
            commands::remember_app_handle(app.handle());

            // 显式设置窗口图标：Linux dev 模式没有 .desktop 入口，
            // 不设置则任务栏回退为 WebKit 默认图标，与应用内品牌图标不一致。
            use tauri::Manager;
            let main_window = app
                .get_webview_window("main")
                .or_else(|| app.webview_windows().into_values().next());
            match main_window {
                Some(window) => {
                    match tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png")) {
                        Ok(icon) => {
                            if let Err(e) = window.set_icon(icon) {
                                eprintln!("⚠ [icon] 设置窗口图标失败: {e}");
                            }
                        }
                        Err(e) => eprintln!("⚠ [icon] 解码窗口图标失败: {e}"),
                    }
                }
                None => eprintln!("⚠ [icon] 未找到主窗口，跳过窗口图标设置"),
            }

            #[cfg(desktop)]
            {
                use tauri_plugin_updater::UpdaterExt;
                // 注册 updater 插件（Linux/Windows/macOS）
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
                // 注册 process 插件（用于 update 安装后 relaunch 重启应用）
                app.handle().plugin(tauri_plugin_process::init())?;
                // 预热 updater 句柄：仅验证配置（pubkey/endpoints）能否正确解析，
                // 不在启动时发起网络请求——网络检查由前端 useEffect 统一调度，
                // 避免 setup 同步闭包内 .await 与应用首屏渲染争用资源。
                // check() 是 async；这里仅触发一次 get_latest_release_no_download
                // 之外的配置加载，将可能的 pubkey 错误暴露到 stderr。
                if let Err(e) = app.handle().updater() {
                    eprintln!("⚠ [updater] 启动时获取 updater 句柄失败: {e}");
                }
            }
            let _ = app; // mobile 路径下不使用
            Ok(())
        })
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
            commands::set_project_path,
            commands::workspace_fingerprint,
            // AI 聊天
            commands::chat_send,
            commands::chat_regenerate,
            commands::chat_cancel,
            commands::chat_pending_turn,
            commands::chat_resume_turn,
            // 会话线程：历史读取 / 切换 / 新建（左侧线程列表的后端）
            commands::chat_history,
            commands::session_open,
            commands::session_new,
            commands::active_session_id,
            // 会话运行态（每会话取消令牌与状态）：并行的地基，UI 接入在下个增量
            commands::session_runtime_list,
            // 会话独立工作区（worktree 隔离）：创建与释放
            commands::session_worktree_create,
            commands::session_worktree_release,
            // 孤儿 worktree 回收（进程崩溃后磁盘上残留的受管工作区）
            commands::session_worktree_orphans,
            commands::session_worktree_prune,
            // 事件回放：切回仍在后台跑的会话时补渲染缺口
            commands::session_events_since,
            // daemon 连接模式（M4）
            commands::get_daemon_connection_mode,
            commands::set_daemon_connection_mode,
            commands::list_sessions,
            // daemon 登录自启（平台矩阵缺口 G1；登记当前项目为工作区）
            commands::get_daemon_autostart,
            commands::set_daemon_autostart,
            // 模型配置
            commands::get_model_config,
            commands::set_model_config,
            commands::switch_model,
            // 集成终端
            commands::terminal_create,
            commands::terminal_write,
            commands::terminal_kill,
            // Git
            commands::git_info,
            commands::git_status,
            commands::git_diff,
            commands::git_stage,
            commands::git_unstage,
            commands::git_discard,
            commands::git_commit,
            commands::git_push,
            commands::git_pull,
            // SOLO 模式
            commands::solo_start,
            commands::solo_confirm,
            commands::solo_cancel,
            // 代码补全
            commands::code_completion,
            // 智能代码审查
            commands::code_review,
            // 公众号激活（免费通道配额绑定）
            commands::fetch_gateway_qrcode,
            commands::fetch_gateway_activation,
            // 需求规格生成
            commands::spec_generate,
            // 调试器
            commands::debug_start_python,
            commands::debug_run_tests,
            // 全局搜索
            commands::global_search,
            // 资源面板（平台矩阵缺口 G2）
            commands::resource_stats,
            // Agent 管理
            commands::list_agents,
            commands::create_agent,
            commands::delete_agent,
            // 子智能体
            commands::subagent_run,
            commands::subagents_list,
            commands::subagent_cancel,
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
            // 内置离线问答库（本地命中高频问题，不走大模型）
            commands::qa_library_lookup,
            commands::qa_library_record_pending,
            commands::qa_library_stats,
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
            // dt_frame 专属（侧栏面板）
            commands::dtframe_detect_workspace,
            commands::dtframe_list_modules,
            commands::dtframe_create_module,
            commands::dtframe_delete_module,
            commands::dtframe_setup_reference,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
