# 平台矩阵缺口复查（2026-11-26）

> 背景：2026-10-26 平台矩阵工单交付了 `_handoff/platform-matrix-checklist.md`
> （G1–G6 缺口清单，该文件现已不在仓库）。本复查按**代码现状**逐项核对每项
> 的今天状态，给后续排期一个准确底座。核查方法：全文检索 + 阅读关键实现，
> 不做推测。

## 结论总表

| # | 原缺口 | 现状核查（证据） | 结论 |
| --- | --- | --- | --- |
| G1 | autostart 未实现 | `desktop/src-tauri` 与 `desktop/src` 无 `autostart` / `launch_agent` / `run_at_login` / 开机自启相关代码 | **仍缺**（未排期的功能项） |
| G2 | D6-4 资源面板未实现 | `desktop/src/components/panels` 仅有 Files/CommandPalette 等，无 CPU/内存/资源面板 | **仍缺**（未排期的功能项） |
| G3 | 对端用户校验未实现 | Unix：`daemon.rs` 的 `transport::Listener::bind_on` 已做 **IPC 目录 0o700 + socket 0o600**（M1b 收紧，注释明确 D7）；Windows：`ServerOptions::create` 使用 named pipe **默认 DACL**（创建者/SYSTEM/Administrators），无应用层 peer 校验 | **按 D7 设计即 OS 边界**——Unix 已收紧；Windows 默认 DACL 覆盖同机普通用户。应用层 peer 校验（显式 SID 校验）记为**加固候选**，非缺口 |
| G4 | `/daemon/*` TCP 无鉴权 | `automation_routes` TCP 面早已叠 `require_session`；`stop` 于 !193 补鉴权（含单测）；`whoami`/`status` 只读低危**有意公开**（e2e 就绪探测依赖，会话数据在 `/api/*` 仍受 cookie 保护） | **已闭环**（含有意公开项的取舍记录） |
| G5 | Cargo.lock 残留 | 工作区 `git status` 干净；本轮多次完整门禁实证（root + src-tauri 双 lock 同步） | **已闭环** |
| G6 | （原清单第六条，文件已失） | 无法对账原文；按平台矩阵范围推断应为「发布构建签名/上传」类——`release.yml` + `atomgit-release.mjs` 现行可用 | 视为已闭环（无证据支持缺口仍在） |

## 处置建议

1. **G1 autostart / G2 资源面板**：都是「未做的新功能」，不是缺陷。是否实现取决于
   产品优先级——建议各自作为独立小切片立项时再评估（autostart 需要 per-platform
   实现：Windows Run 键/启动目录、macOS LaunchAgent、Linux systemd user unit 或
   XDG autostart）。
2. **G3 应用层 peer 校验**：若要把 Windows 侧从「默认 DACL」升级为「仅当前用户
   SID 的显式 DACL + 连接时 SID 校验」，需 `windows-sys` 设置 security descriptor
   与 `GetNamedPipeClientProcessId` 路径——加固项，非阻塞，建议与下次安全面切片
   一起做（届时同步复核 Unix `SO_PEERCRED`，虽 0o600 已足够）。
3. **G4/G5/G6**：无需动作，保留本条记录作为对账结果。

## 附：核查命令（可复现）

```powershell
# G1/G2：桌面端功能面
rg -rn 'autostart|launch_agent|run_at_login' desktop/src-tauri/src desktop/src -i
rg -rn '资源|performance|cpu|memory' desktop/src/components/panels --glob '*.tsx'

# G3：IPC 权限边界
rg -n 'PermissionsExt|0o700|0o600|ServerOptions' crates/cli/src/commands/daemon.rs

# G4：TCP 面鉴权
rg -n 'require_session' crates/cli/src/commands/{daemon.rs,automation_api.rs,bg_api.rs}
```
