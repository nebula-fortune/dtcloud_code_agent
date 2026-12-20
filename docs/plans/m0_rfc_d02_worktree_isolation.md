# M0 RFC D-02：子代理 worktree 隔离

状态：**已拍板**（2026-12-20，M0 评审；对应 OD-3，按推荐采纳）。
实现工作包：16.1a（worktree API/安全加固/所有权）、16.1b（workspace/sandbox/root 基础设施）、16.1c（语义冲突提示）、16.4（CLI/API/看板）。
关联：`crates/core/src/worktree.rs`（受管 worktree，现状根在数据目录）、`crates/permission/src/sandbox.rs`（`PROTECTED_BASENAMES`，:22）、!295（信任语义前置已合入）。

## 1. 拍板结论：OD-3 受管 worktree 根目录

**移出数据目录**，落到平台状态目录：

- Windows：`%LOCALAPPDATA%\dtcloud-code\worktrees\<id>`
- Unix：`$XDG_STATE_HOME/dtcloud-code/worktrees`（默认 `~/.local/state/dtcloud-code/worktrees`）

理由：

- `PROTECTED_BASENAMES` 对数据目录的保护**保持原样**——不为 worktree 给沙箱开特例；开特例等于削弱「沙箱进程不碰数据目录」这条底线，且后续每个新特性都想再来一个特例。
- worktree 生命周期与数据目录重置**解耦**：重置/迁移配置不会掳走还挂着的 worktree（worktree 引用的是用户真实仓库的分支，本来就不该随配置消失）。
- 平台状态目录语义（长期缓存/状态，非用户文档、非配置）与 worktree 定位一致。

`sandbox.rs` 的 `PROTECTED_BASENAMES` 判定不改；`worktree.rs::worktree_root_dir()`（:270，现为 `dtcloud_data_dir_or_temp().join("worktrees")`）改为新根，HOME/状态目录不可解析时维持现有「带用户名隔离的临时目录」回退，不回退 cwd。

## 2. base ref / 分支唯一性 / 所有权

- **base ref**：create 必须显式给 `--base <ref>`；落库前 `git check-ref-format` 校验，拒绝 `--` 开头与选项形参数。
- **分支名**：`dtcode/<uuid>`（不再用用户输入拼分支名）；同 base 可并存多个 worktree。
- **所有权清单**：`worktrees/index.json`（0600，原子写）记录 id → {repo、base、分支、创建时间、pid、cwd 快照}；list/remove/清理**只认清单**，废弃「按目录名前缀匹配」——前缀匹配会把用户手工建的 worktree 误当受管删掉。

## 3. 子代理沙箱与根绑定

- **沙箱根重建**：subagent 的 Sandbox/Registry/文件工具 workspace root 一律以 **worktree 路径**重建（16.1b），不是继承父代理的根——现状多数工具没有 workspace root、`Sandbox::resolve_path` 对已存在相对路径按**进程 cwd** canonicalize（worktree 会话里 cwd 是父仓库），这是越界写的主要通道。
- **相对路径**：resolve_path 对已存在路径也按**当前沙箱根**（非进程 cwd）解析；canonicalize 后必须在沙箱根内，否则拒绝。
- **symlink / UNC**：沙箱边界检查逐级解析祖先 symlink；Windows 显式拒绝 UNC 路径进入写边界（`\\server\share` 不视为根内）。回归测试包含 committed symlink、Windows junction、UNC 三种形态。
- **读边界**：worktree 会话默认只读 worktree + 仓库 `.git`（git 操作需要）；用户全局配置的额外只读目录照常生效。
- **OS 沙箱**：worktree 会话沿用现有 OS 级沙箱策略（landlock/seccomp / Windows 受限 token），根换成 worktree。
- **全工具 workspace root**：read/write/edit/grep/glob/ls/codegraph/LSP 全部接 workspace root 注入（16.1b 清单逐工具核对，不允许「大部分工具」）。

## 4. 进程全局状态与锁

- 清理进程全局串扰：`DTCLOUD_CODE_PROJECT_ROOT` 与进程 cwd 在 worktree 会话内不得泄漏给兄弟会话（16.1b 移除全局变量，改为显式传参）。
- **file lock**：worktree 级锁按 canonical 路径 + 跨进程边界声明——进程内锁不声明跨进程语义；跨进程（task-run v2 的 worktree 任务）用文件锁（锁文件放 worktree 内，跟随清理）。

## 5. git 加固

worktree 内跑 git（status/add/commit 等）沿用 !294 的 `hardened_git` 底座并**加强**：`GIT_CONFIG_NOSYSTEM=1` 在这里**需要**（与 clone 不同，worktree 操作会在不受信仓库里跑 git，仓库本地配置可被污染）；清仓库定位变量、`--` 结束选项、`core.hooksPath` 指向空目录（钩子不得因 worktree 操作触发）。

## 6. 清理策略与信任语义

- remove/prune：先 dry-run（列出将删的分支/worktree），脏检查（未提交改动/未推送提交 → 默认拒绝，`--force` 才继续）；持久化占用元数据（哪个会话/任务正在用）。
- **信任语义**：worktree 继承父仓库的信任状态（!295 的内容指纹随 checkout 变化——worktree 是同一仓库的另一个 checkout，指纹按 worktree 自己的路径计算，受信仓库的 worktree 不自动受信，按 `trust add` 对 worktree 路径的授权为准；hooks/MCP/plugins 闸门在 worktree 会话内照常生效）。
- **语义冲突提示**：create 时若 worktree base 与父会话当前分支分叉过大（heuristic：ahead/behind 阈值），提示「父子会话将看到不同代码」；编辑同一文件由 file lock + 落盘冲突检测兜底。

## 7. 测试计划

- 受管 worktree 创建/清理全链路（含 Windows junction 与 UNC 拒绝、symlink 逃逸拒绝）。
- 沙箱根重建后：子代理写 worktree 外路径 → 拒绝（逐工具矩阵）。
- 所有权清单：手工建的 worktree 不被 prune 误删；脏 worktree 默认拒绝清理。
- git 加固：污染仓库本地 config/hooks 后跑 worktree 操作不生效。
- 信任语义：受信父仓库 + worktree 内改 hooks → 被内容指纹拦截。
