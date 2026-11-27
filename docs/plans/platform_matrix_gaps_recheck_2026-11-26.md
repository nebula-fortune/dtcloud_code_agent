# 平台矩阵缺口复查（2026-11-26；2026-11-27 更新处置）

> 背景：2026-10-26 平台矩阵工单交付了 `_handoff/platform-matrix-checklist.md`
> （G1–G6 缺口清单，该文件现已不在仓库）。本复查按**代码现状**逐项核对每项
> 的今天状态，给后续排期一个准确底座。核查方法：全文检索 + 阅读关键实现，
> 不做推测。
>
> **2026-11-27 更新**：G1–G3 已各自立项并落地为独立 PR（见各行）。落地过程中
> 实测**推翻了 G3 行「默认 DACL 仅当前用户」这一前提**，该行已更正；G1 行查明
> daemon 是单工作区的，方案据此调整。

## 结论总表

| # | 原缺口 | 现状核查（证据） | 结论 |
| --- | --- | --- | --- |
| G1 | autostart 未实现 | 已实现（!209，2026-11-27）：`dtcode daemon start --detach/--cwd`、`dtcode daemon autostart enable\|disable\|status`（HKCU Run 键 / LaunchAgent / XDG autostart，不是服务）、Desktop 设置开关。实现记录：`docs/plans/platform_gaps_g1_daemon_autostart.md`（随 !209 合并进 master） | **已闭环**。Windows 本机真机实测（真实 Run 键往返 16/16）；macOS / Linux 的平台副作用只做过交叉编译检查与 CI 单测，未实机验证 |
| G2 | D6-4 资源面板未实现 | 已实现（!210，2026-11-27）：`core::process_stats`（零新依赖）、`/daemon/status` 的 `resources` 块、`/api/admin/stats` 的 `process` 块、Desktop 侧栏「资源监控」面板。实现记录：`docs/plans/platform_gaps_g2_resource_panel.md`（随 !210 合并进 master） | **首片闭环**（进程资源 + 会话池；Windows 实测并与操作系统读数对账）。D6-4 的 bg / automation 计数与最近 run 摘要留后续 |
| G3 | 对端用户校验未实现 | **更正**：Windows 的默认安全描述符并不仅限当前用户——`CreateNamedPipeW` 传 NULL 安全属性时实测为 `D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<创建者>)(A;;FR;;;WD)(A;;FR;;;AN)`（Everyone / Anonymous 只读，可连上并占住实例；SYSTEM / Administrators 完全控制）。!206（2026-11-27）落地两层边界：每个 pipe 实例带显式 DACL `D:P(A;;GA;;;<用户 SID>)` + 连接时比对客户端进程主令牌的 SID，两层均 fail-closed。Unix 侧维持目录 0700 + socket 0600 | **已加固**（Windows 本机单测 + 真机冒烟）。遗留观察：pipe 名是机器级全局，多用户机器上第二个用户无法启动自己的 daemon（非回归） |
| G4 | `/daemon/*` TCP 无鉴权 | `automation_routes` TCP 面早已叠 `require_session`；`stop` 于 !193 补鉴权（含单测）；`whoami`/`status` 只读低危**有意公开**（e2e 就绪探测依赖，会话数据在 `/api/*` 仍受 cookie 保护） | **已闭环**（含有意公开项的取舍记录） |
| G5 | Cargo.lock 残留 | 工作区 `git status` 干净；本轮多次完整门禁实证（root + src-tauri 双 lock 同步） | **已闭环** |
| G6 | （原清单第六条，文件已失） | 无法对账原文；按平台矩阵范围推断应为「发布构建签名/上传」类——`release.yml` + `atomgit-release.mjs` 现行可用 | 视为已闭环（无证据支持缺口仍在） |

## 处置记录（2026-11-27）

- **G1 → !209**。立项时查出两件事并据此改了方案：① daemon 是单工作区的（`serve.rs`
  的项目文件 / checkpoint / watch / 沙箱根全读 `std::env::current_dir()`），而启动器
  拉起进程时的工作目录不可控——所以自启项总是显式带 `--cwd`，工作区校验拒绝
  文件系统根与用户主目录；② Windows 的 `--detach` 会带走调用方的管道（脚本 /
  CI / 桌面端要等 daemon 退出才读到 EOF），已修并有三进程回归测试。
- **G2 → !210**。desktop bundle 总量基线按惯例从 3800 上调到 3810 KiB
  （面板走懒 chunk，注释写明了与 !209 各自的增量）。
- **G3 → !206**。batch7 RFC §D7 的 IPC 一行同步更正；「自启」一行对齐实际命令名随 !209。
- **顺带修掉的两个 master 既有问题**（做完整门禁时发现，与本轮功能无关）：
  !207——`glob_grep_integration` 里 batch10 S2 遗留的过期断言，令
  `cargo test --workspace` 一直红（quick 门禁只跑 `--lib` 所以没暴露）；
  !208——desktop lock 的 `cookie` 0.18.1 命中 RUSTSEC-2026-0594。
- **合并顺序**：!209 已叠加 !206（需在 !206 之后合并）；其余 PR 两两之间、以及
  五个分支累积合并均无冲突（2026-11-27 以 `git merge-tree` 试算，并把合并态检出
  跑过 `cargo test --workspace` 2753 个测试、desktop 58 个、前端 733 个、e2e 23 个）。

## 后续候选（未排期）

- **daemon 多工作区**：会话携带自己的 cwd。在此之前共享 daemon 一次只服务一个
  工作区，Desktop 的自启开关登记的是开启时的当前项目。
- **Linux systemd user unit**：XDG autostart 只在图形登录时生效，纯 SSH / 无桌面
  环境不适用。
- **资源面板的其余 D6-4 项**：bg / automation 计数、最近 10 次 run 摘要、历史曲线。
- **macOS 实机验证**：G1 的 LaunchAgent / `launchctl` 分支、G2 的 `getrusage` /
  `task_info` 分支都只做过交叉编译检查。
- Windows pipe 名按用户区分（多用户机器）。

## 附：核查命令（可复现）

```powershell
# G1/G2：桌面端功能面
rg -n 'autostart|resource_stats' desktop/src-tauri/src desktop/src -i
rg -n 'process_stats|resources' crates/core/src/process_stats.rs crates/cli/src/commands/daemon.rs

# G3：IPC 权限边界（显式 DACL + 对端 SID 校验）
rg -n 'PipeSecurity|create_server_instance|verify_client' crates/core/src/daemon_ipc_security.rs crates/cli/src/commands/daemon.rs

# G4：TCP 面鉴权
rg -n 'require_session' crates/cli/src/commands/{daemon.rs,automation_api.rs,bg_api.rs}
```
