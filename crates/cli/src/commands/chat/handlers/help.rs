use super::*;

pub(super) fn handle_quit() -> SlashCommandResult {
    eprintln!("再见！");
    SlashCommandResult::Quit
}

pub(super) fn handle_help() -> SlashCommandResult {
    eprintln!("\x1b[1m斜杠命令:\x1b[0m");
    eprintln!("  /help, /h                    — 显示帮助");
    eprintln!("  /quit, /q                    — 退出");
    eprintln!("  /clear                       — 清空对话历史（保留当前会话 ID）");
    eprintln!(
        "  /new                         — 开启新会话（生成新 SID，之前会话用 /resume <id> 恢复）"
    );
    eprintln!("  /undo                        — 撤销上一次自动提交 (git reset)");
    eprintln!("  /diff                        — 查看当前工作区与 HEAD 的差异 (git diff)");
    eprintln!("  /changes                     — 查看最近的自动提交历史 (git log)");
    eprintln!("  /discard [path]              — 逐文件裁决 (Edit History):无参列出与 HEAD 有差异的文件; /discard <path> 回滚单文件到 HEAD (git checkout)");
    eprintln!("  /mode [name]                 — 查看/切换执行模式 (plan/build/auto/yolo)，热切换无需重启 (REPL 专用，TUI 中由 Shift+Tab 切换)");
    eprintln!("  /agent [name]                — 查看/切换 agent identity (对标 OpenCode per-agent Ruleset:build 全权限 / plan 只读+落盘,热切换切整套 ruleset+prompt+model) (REPL 专用)");
    eprintln!("  /plan [task]                — Plan/Build 双主代理 (对标 OpenCode)：/plan <task> 落盘 plan；/plan exit 切 build 执行 (REPL 专用)");
    eprintln!("  /model [name]                — 查看/切换模型 (同 provider 端点的 sibling 模型，热切换无需重启) (REPL 专用)");
    eprintln!("  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效) (REPL 专用)");
    eprintln!("  /effort [level]              — 查看/切换 reasoning 强度 (low/medium/high，DeepSeek-R1/o-series/GLM/Anthropic 热生效) (REPL 专用)");
    eprintln!("  /webui                        — 启动进程内 webui 本地服务器（浏览器打开嵌入 SPA，对标参仓 AtomCode /webui）(TUI 专用，命令行请直接跑 dtcode webui)");
    eprintln!(
        "  /add-dir [path]              — 查看/添加额外可写目录到沙箱 (多 root 工作流，热生效)"
    );
    eprintln!("  /cost                        — 显示累计 token 使用统计");
    eprintln!("  /usage                       — 显示当前 + 所有已配置模型的剩余 token 额度（小时窗口 + 周窗口）");
    eprintln!(
        "  /status                      — 能力体系运行时面板（开关/候选池/会话统计/降级计数）"
    );
    eprintln!("  /compact                     — 手动触发上下文压缩");
    eprintln!("  /distill [focus]             — 回顾近期工作流并打包高置信度候选为 skill/command（对标 MiMo，后台跑）");
    eprintln!("  /skill [name] [args]         — 列出/调用 skill 模板（从 ~/.dtcloud-code/skills/ 和 ./.dtcloud-code/skills/ 加载，对标参仓 skill 菜单 UI）");
    eprintln!("  /context                     — 显示当前上下文占用");
    eprintln!("  /image <路径>                — 读取图片文件（base64 + 元数据）");
    eprintln!("  /sessions                    — 列出已保存的会话（含 AI 标题）");
    eprintln!("  /resume <id>                 — 恢复指定会话继续对话（用 /sessions 列出 id）");
    eprintln!("  /bg <prompt>                 — 后台执行一个任务");
    eprintln!("  /bg list                     — 列出后台会话");
    eprintln!("  /bg drop <N>                 — 删除后台会话 N");
    eprintln!("  /loop <prompt>               — 循环执行任务（重复运行直到上限）");
    eprintln!("  /loop max <N> <prompt>       — 循环执行（指定最大迭代次数）");
    eprintln!("  /loop stop                   — 停止当前循环任务");
    eprintln!("  /loop status                 — 查看循环状态");
    eprintln!("  /app                         — 生成移动端同步 QR 码");
    eprintln!("  /plugin install <git-url>    — 安装插件");
    eprintln!("  /plugin list                 — 列出已安装插件");
    eprintln!("  /plugin remove <名称>        — 移除插件");
    eprintln!();
    SlashCommandResult::Continue
}
pub(super) fn print_slash_help() {
    eprintln!("\x1b[1;36m可用斜杠命令:\x1b[0m");
    eprintln!("  \x1b[1m/help\x1b[0m, /h        — 显示完整帮助");
    eprintln!("  \x1b[1m/quit\x1b[0m, /q        — 退出");
    eprintln!("  \x1b[1m/clear\x1b[0m           — 清空对话历史");
    eprintln!("  \x1b[1m/undo\x1b[0m            — 撤销上一次自动提交");
    eprintln!("  \x1b[1m/diff\x1b[0m            — 查看工作区差异");
    eprintln!("  \x1b[1m/changes\x1b[0m         — 查看自动提交历史");
    eprintln!("  \x1b[1m/discard\x1b[0m [path]  — 回滚单文件");
    eprintln!("  \x1b[1m/mode\x1b[0m [name]     — 切换执行模式");
    eprintln!("  \x1b[1m/agent\x1b[0m [name]    — 切换 agent 身份");
    eprintln!("  \x1b[1m/plan\x1b[0m [task]     — Plan/Build 双主代理");
    eprintln!("  \x1b[1m/model\x1b[0m [name]    — 切换模型");
    eprintln!("  \x1b[1m/effort\x1b[0m [level]  — 调整 reasoning 强度");
    eprintln!("  \x1b[1m/add-dir\x1b[0m [path]  — 添加可写目录");
    eprintln!("  \x1b[1m/skill\x1b[0m [name]    — 列出/调用 skill");
    eprintln!("  \x1b[1m/sessions\x1b[0m        — 列出会话");
    eprintln!("  \x1b[1m/resume\x1b[0m <id>     — 恢复会话");
    eprintln!("  \x1b[1m/distill\x1b[0m [focus] — 提炼 skill");
    eprintln!("  \x1b[1m/compact\x1b[0m         — 压缩上下文");
    eprintln!("  \x1b[1m/bg\x1b[0m <prompt>     — 后台执行任务");
    eprintln!("  \x1b[1m/plugin\x1b[0m <action> — 管理插件");
    eprintln!("  \x1b[1m/image\x1b[0m <path>    — 读取图片");
    eprintln!();
    eprintln!("  输入 \x1b[1m!<cmd>\x1b[0m 直接执行 shell 命令");
    eprintln!("  输入 \x1b[1m/help\x1b[0m 查看完整帮助");
}
