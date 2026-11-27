# 平台矩阵缺口 G1：daemon 登录自启（per-platform）

> 状态：**已实现，待评审合并**。缺口出处：
> [platform_matrix_gaps_recheck_2026-11-26.md](platform_matrix_gaps_recheck_2026-11-26.md) G1；
> 设计约束：[batch7 RFC](batch7_rfc_daemon_automations.md) §D6-1（默认不自启）、
> §D7「自启（opt-in）」。本文件是立项 + 实现记录。
>
> 验证边界：Windows 的平台副作用在本机实测（真实二进制冒烟 16/16）；macOS /
> Linux 的平台副作用（LaunchAgent / XDG 文件落位、`launchctl` 调用）**未实机
> 验证**——CI 只跑 ubuntu 且只覆盖纯函数与文件往返，launchctl 分支没有任何
> 自动化覆盖。

## 1. 做了什么

| 面 | 内容 |
| --- | --- |
| core | `crates/core/src/autostart.rs`：登记状态的读 / 写 / 删（Windows HKCU Run 键、macOS LaunchAgent、Linux XDG autostart）；工作区校验；后台进程派生的平台细节 |
| CLI | `dtcode daemon start [--detach] [--cwd <dir>]`；`dtcode daemon autostart <enable\|disable\|status>`；`/daemon/status` 增加 `workspace` 字段 |
| Desktop | 设置 → 连接模式里新增「登录时自动启动 daemon」开关（`get_daemon_autostart` / `set_daemon_autostart`） |

## 2. 关键设计决策

### D1 不是服务，是当前用户的会话启动项

沿用 batch7 §D7：不装 Windows 服务、不引 SYSTEM、不需要管理员权限。

| 平台 | 落点 | 登记的命令 | 是否 `--detach` |
| --- | --- | --- | --- |
| Windows | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `DTCode Daemon` | `"<exe>" daemon start --detach --cwd "<dir>"` | 是（见 D4） |
| macOS | `~/Library/LaunchAgents/com.dtcloud.codeagent.daemon.plist`，`RunAtLoad`，不设 `KeepAlive` | `<exe> daemon start --cwd <dir>` | 否（launchd 托管，前台运行；`--detach` 会让 launchd 把任务记为已结束） |
| Linux | `$XDG_CONFIG_HOME/autostart/com.dtcloud.codeagent.daemon.desktop` | `<exe> daemon start --detach --cwd <dir>` | 是（输出进 `daemon.log`，不散落在会话日志） |

### D2 登记状态以 OS 启动项为唯一事实源

与 batch7 §D6-1 文字里的「`[daemon] autostart` 配置项」**有意不同**：没有新增
配置字段。两处状态必然漂移——用户在系统「启动应用」里关掉启动项之后，配置会
说谎。`autostart status` 与 Desktop 开关都直接读登记处。

### D3 daemon 是单工作区的——自启项必须钉住一个工作区

这是立项过程中查出的前提约束，改变了方案：

- `serve.rs` 里项目文件列表、checkpoint、watch、fuzzy 路径、会话的沙箱根全部读
  `std::env::current_dir()`；`POST /api/session/new` 不带任何参数。也就是
  **daemon 的工作区 = 它启动时所在的目录**。
- 而启动器拉起进程时的工作目录不可控（Windows Run 键是 system32 或主目录，
  launchd 默认是 `/`）。不处理的话，自启的 daemon 会以主目录甚至 `/` 作为
  workspace-write 的沙箱根——一登录就有一个写权限覆盖整个主目录的 agent 在
  后台跑。

所以：`daemon start` 增加 `--cwd`；自启登记**总是**显式带上工作区。工作区校验
（`core::autostart::daemon_workspace`，CLI 与 Desktop 共用）：

- 必须是已存在的目录；
- 不能是文件系统根（工作区就是会话的沙箱根）；
- 不能是用户主目录——终端默认就落在主目录，以它为工作区几乎总是手滑。

### D4 Windows 需要 `--detach`，并且不能带走调用方的管道

Run 键登记的是控制台程序，登录时 shell 会给它开窗口。`--detach` 让父进程派生
无窗口的 daemon 后尽快退出（仍会有一个百毫秒级的闪窗，见 §5）。子进程走的是
同一条前台 `start` 路径，父进程只负责派生与就绪确认（30s 上限）。

真机冒烟抓到一个真实缺陷：子进程以 `bInheritHandles = TRUE` 创建，会把父进程
的 stdout / stderr 一并带走——调用方若用管道接收输出（脚本、CI、桌面端），
管道写端被 daemon 一直持有，调用方要等 daemon 退出才读到 EOF。修复见
`prepare_detached_spawn`：派生前把本进程的标准句柄改成不可继承。回归测试用三个
进程复现调用链（调用方 → 中间进程 → 长活孙进程），变异验证（去掉修复）确认
它在 15s 超时后失败。

### D5 Desktop 登记的是 PATH 上的 CLI + 当前打开的项目

桌面应用自身不是 CLI；`set_daemon_autostart(true, project_path)` 用
`daemon_from_path` 在 PATH 上找 `dtcode.exe`（只认 `.exe`：`.cmd` / `.bat` 垫片做
启动项会拉起控制台窗口，引号规则也不同），把当前项目登记为工作区。没有项目时
返回 `[no_project]` 前缀；找不到 CLI 时给出可操作的指引。只登记、不启动
（D6-1：不隐式拉起）。

## 3. 使用面

```text
dtcode daemon autostart enable [--cwd <dir>]   # 登记登录自启；默认当前目录
dtcode daemon autostart disable                # 取消（幂等；不影响正在运行的 daemon）
dtcode daemon autostart status                 # enabled | disabled
dtcode daemon start --detach --cwd <dir>       # 现在就后台启动（输出进 ~/.dtcloud-code/daemon.log）
dtcode daemon status --json                    # 含 workspace 字段
```

## 4. 测试

| 层 | 用例 | 结果 |
| --- | --- | --- |
| core 单测（全平台） | daemon 命令形态（钉住工作区）、相对路径拒绝、verbatim 前缀剥离、Windows 命令行引号（MSVCRT 规则）、XDG `Exec` 百分号编码、LaunchAgent plist 的 XML 转义、PATH 查找（空条目 / 可执行位） | 通过 |
| core 单测（Linux） | XDG 文件往返；`write_new_or_replace` 替换的是符号链接本身 | 由 CI 覆盖 |
| core 单测（Windows） | HKCU **专属临时子键**的登记往返（不碰真实 Run 键）：未登记时取消幂等、重复登记覆盖、带空格的工作区被加引号 | 本机通过 |
| core 回归（全平台） | 三进程：派生的孙进程不得带走调用方的管道（变异验证确认有效） | 本机通过 |
| cli 单测 | 工作区校验（存在 / 非根 / 非主目录）、`--http` 仍限 loopback、`/daemon/status` 的 `workspace` 字段 | 本机 12 个 daemon 用例全绿 |
| desktop Rust | 登记错误的中文文案与可操作指引 | 本机通过 |
| desktop TS | 适配层命令名与参数；开关：开启时传当前项目、失败时保持未勾选、不支持的平台禁用 | 本机 20 个用例全绿 |
| 真机冒烟（Windows） | 真实二进制 + 真实 Run 键往返（开始前检查无同名登记项、结束后复核无残留）、`--detach`、`status.workspace`、无可见窗口、`daemon.log`、重复 `--detach`、`stop` 干净退出 | 16/16 |

## 5. 遗留与后续

- **daemon 多工作区**：会话携带自己的工作区（`/api/session/new` 收 cwd、各处
  `current_dir()` 改为按会话解析）——独立立项。在此之前共享 daemon 一次只能
  服务一个工作区，Desktop 开关登记的是**开启时**的当前项目，换项目后需要重新
  开关一次（界面文案已注明）。
- **Linux systemd user unit**：XDG autostart 只在图形登录时由桌面环境拉起；
  纯 SSH / 无桌面环境不生效。需要时作为第二种登记方式补。
- **登录闪窗**：Run 键启动控制台程序的固有现象，父进程已尽快退出。彻底消除
  需要一个 GUI 子系统的启动器桩或 Task Scheduler 方案，收益小，暂不做。
- **macOS / Linux 未实机验证**：见文首的验证边界。
- README 目前没有 daemon 章节，登录自启的文档只在本文件与 `--help` 里。
