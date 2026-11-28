# 平台矩阵缺口 G2：资源面板（Desktop）

> 状态：**已实现，待评审合并**。缺口出处：
> [platform_matrix_gaps_recheck_2026-11-26.md](platform_matrix_gaps_recheck_2026-11-26.md) G2
> （D6-4 资源面板未实现）；设计约束：[batch7 RFC](batch7_rfc_daemon_automations.md)
> §D6-4「资源占用透明：RSS 内存 / uptime / 不加新依赖」。本文件是立项 + 实现记录。
>
> 验证边界：Windows 的采样在本机实测并与操作系统读数对账；Linux 的 `/proc` 路径由
> CI（ubuntu）真实执行；macOS 的 `getrusage` / `task_info` **只做过交叉编译检查
> （clippy 干净），没有在 macOS 上运行过**。

## 1. 做了什么

| 层 | 内容 |
| --- | --- |
| core | `crates/core/src/process_stats.rs`：`sample()` 读自身进程的常驻内存 / 峰值 / 累计 CPU 时间 / 线程数，零新依赖 |
| daemon / serve | `/daemon/status` 增加 `resources` 块；`/api/admin/stats` 增加 `process` 块（D6-4 点名的端点） |
| Desktop 后端 | Tauri 命令 `resource_stats`：共享模式看 daemon，本进程模式看应用自己 |
| Desktop 前端 | 侧栏「资源监控」面板（system 组，设置上方）：进程 / 运行时长 / 内存 / CPU / 线程；共享模式下另有会话池 |

## 2. 关键设计决策

### D1 只读自身进程，不引 `sysinfo`

不枚举系统进程树——不需要提权，也不为此扩大系统调用面。各平台用系统自带的接口：

| 平台 | 内存 | CPU 时间 | 线程数 |
| --- | --- | --- | --- |
| Windows | `GetProcessMemoryInfo`（工作集 / 峰值） | `GetProcessTimes` | Toolhelp 线程快照里数 owner 是本进程的条目 |
| Linux | `/proc/self/status` 的 `VmRSS` / `VmHWM` | `/proc/self/stat` 的 utime + stime，按 `sysconf(_SC_CLK_TCK)` 换算 | `/proc/self/stat` 的 num_threads |
| macOS | `task_info(MACH_TASK_BASIC_INFO)`；峰值取 `ru_maxrss` | `getrusage` | 未取（显示「—」） |

取不到的指标一律是 `null`，面板显示为「—」，**不用 0 冒充**（0 字节内存、0 线程是
会误导人的「有效值」）。

### D2 后端给累计 CPU 时间，占用率由前端求差

后端无状态：只报累计 CPU 秒。前端拿相邻两份采样算
`Δcpu / Δt / 逻辑处理器数`，口径是「占全机算力的百分比」——单核跑满在 8 核机器上
显示 12.5%，与任务管理器一致。首次采样没有前一份，显示「—」。

### D3 数据源随连接模式切换

- 共享模式：经 IPC 取 daemon 的 `/daemon/status`（进程资源）与 `/api/admin/stats`
  （会话池）。daemon 未运行时如实上报 `running: false`，面板给出启动指引——**不隐式
  拉起**（D6-1）。会话池是次要信息，取不到只是不显示那一行。
- 本进程模式：采样桌面应用自己；运行时长从应用启动时刻算（`AppState.started_at`），
  而不是面板首次打开的时刻。
- 面板对旧版 daemon（没有 `resources` 块） graceful：各项显示「—」。

### D4 面板形态与体积预算

侧栏面板而非底部 tab：它是一个「看一眼」的只读视图，与 MCP / 技能面板同类。
面板本体与面板文案都走懒 chunk（`registerResourcesPanelI18n`，做法同
`settings.model` 的懒注册），entry 里只留 ActivityBar 要用的 `sidebar.resources`。

实测 desktop 总量 3794.9 → 3800.1 KiB（懒 chunk 4.9 KiB + entry 0.4 KiB）。能拆的
都拆了，按 `scripts/check-bundle-budget.mjs` 的惯例把 desktop 总量基线从 3800
上调到 3810 KiB，注释里写明了本面板与同批 G1（!209）各自的增量。

### D5 轮询与可访问性

- 3 秒一次，`setTimeout` 接力而不是 `setInterval`：上一次请求未返回时不叠发。
- 窗口不可见时暂停，恢复可见立即补一次；面板卸载即停。
- 手动「刷新」按钮（键盘可达）；数值区不用 live region，避免读屏每 3 秒被打断。
- 布局用两端对齐的定义列表，窄侧栏下数值列 `min-w-0 break-all`。

## 3. 没做的（D6-4 的其余项，留后续切片）

- **bg 会话数 / automation 数 / 最近 10 次 run 摘要**：`BgHub` 与 automation store
  不在 `AppState` 里，要单独穿线到 `/api/admin/stats`。首片只做「进程资源 + 会话池」。
- 资源历史曲线（sparkline）。
- WebUI 侧的资源展示：WebUI 没有 daemon 面，现有的 PerformanceDiagnostics 是
  进程内指标。
- macOS 的线程数。

## 4. 测试

| 层 | 用例 | 结果 |
| --- | --- | --- |
| core | 本进程真实采样（各平台都该有的指标必须拿得到且数值合理）；`/proc/self/stat` 在最后一个 `)` 之后切分并映射字段（comm 含空格与括号）；`/proc/self/status` 的 kB 行换算 | 本机 3 个通过；后两个在 CI（ubuntu）上也跑 |
| cli | `/daemon/status` 契约新增 `resources`；`/api/admin/stats` 在会话池之外带 `process` | 本机通过 |
| desktop Rust | daemon 两端点 → 面板快照的映射；旧版 daemon 无 `resources` 时为 null | 本机通过 |
| desktop TS | CPU 推导 / 字节与时长格式化（3）；面板：本进程模式、共享模式会话池、daemon 未运行、null 载荷、失败与重试、卸载停轮询（6）；懒注册 i18n 两种语言键集合一致（1）；适配层命令名（1） | 本机全部通过，面板用例连跑 5 轮稳定 |
| 真机冒烟（Windows） | 真实 daemon 的 `status --json`：字段齐全、内存 10 MB–2 GB、峰值 ≥ 当前、线程 > 0、两次采样 CPU 时间单调；**与 PowerShell 读到的同一进程工作集 / 线程数一致** | 7/7 |
| 交叉编译 | 采样模块在 macOS / Linux 目标上 `clippy -D warnings` 干净 | 通过（见文首边界） |

写测试时抓到并修掉的面板缺陷：渲染原先取 `samples[1]`（第二份采样），只采到一份时
面板是空白——放到生产里就是打开面板后的前 3 秒什么都不显示。

## 5. 遗留

- macOS 分支未实机运行；`libc::mach_task_self` 在当前 libc 已标 deprecated（mach API
  拆到了 `mach2` crate），代码里显式 `#[allow(deprecated)]` 并注明不为此引依赖。
- 采样是「调用时读一次」：面板关着时不采样，没有历史可看（见 §3 的曲线）。
