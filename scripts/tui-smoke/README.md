# TUI 冒烟（`npm run smoke:tui`）

在真实的终端里驱动真实的 `dtcode` 二进制：按脚本注入按键、等屏幕出现目标文本、
对着屏幕原文和工作区状态做断言。

单测里的事件是手工构造的，渲染断言通常又先把空白归一，所以有一类问题只有真实
跑一遍才看得出来——松开事件没过滤导致每个键生效两次、换行吞掉词间空格、审批
浮层关掉之后输入框只剩顶边、Ctrl+/ 在某种终端下到达的形态和预期不同。这些
都真实发生过（!227、!228），这套冒烟就是为了让它们不再回来。

**只在 Windows 上运行**：被测的两条输入路径（ConPTY、传统控制台）都是 Windows
的。其它平台上报告「跳过」并以 0 退出（`--require` 时以 1 退出）。

## 组成

| 文件 | 作用 |
| --- | --- |
| [`../tui-smoke.mjs`](../tui-smoke.mjs) | 运行器：准备隔离环境、起 mock 模型、调探针、评估断言。场景与断言都在这里的 `SCENARIOS` |
| [`mock-llm.mjs`](mock-llm.mjs) | 协议级 mock 模型服务（OpenAI 兼容 SSE），让 TUI 跑完整的 agent turn |
| `probe/`（crate `tui-smoke-probe`） | 探针：启动被测程序、注入按键、读屏幕、打印结果。独立于根 workspace |
| [`../tui-smoke.test.mjs`](../tui-smoke.test.mjs) | 运行器纯逻辑的单测，在门禁的 `node --test scripts/*.test.mjs` 里跑 |

### 两条输入路径，两个探针

| 探针 | 路径 | 代表什么 |
| --- | --- | --- |
| `tui-probe` | ConPTY：按键 → VT 序列 → conhost 合成输入记录 | Windows Terminal、VS Code 集成终端 |
| `conhost-probe` | 传统控制台：`WriteConsoleInputW` 注入与键盘驱动同形态的按键记录 | Windows 10 从 cmd / PowerShell 窗口启动 `dtcode` |

同一个 Ctrl+/ 在两条路径上到达 crossterm 的形态就不同（`Char('-') + SHIFT|CONTROL`
对 `Char('/') + CONTROL`），所以两条都要跑。两个探针的脚本格式与输出格式一致，
场景里用 `probe: "pty" | "conhost"` 选择。

物理终端窗口里的手工敲击仍然替代不了——探针只能保证「按键到达 TUI 之后」的行为。

## 用法

```bash
npm run smoke:tui                      # 全部场景
npm run smoke:tui -- --list            # 列出场景
npm run smoke:tui -- --only basics,approval
npm run smoke:tui -- --keep --verbose  # 失败时保留现场并打印完整屏幕
```

| 选项 | 作用 |
| --- | --- |
| `--only a,b` | 只跑指定场景（逗号分隔） |
| `--list` | 列出场景名、探针与一句话说明 |
| `--keep` | 保留现场目录（默认跑完即删；路径会打印在最后） |
| `--verbose` | 打印每个场景的完整探针输出 |
| `--require` | 非 Windows 平台上以 1 退出，而不是跳过 |

全部场景一遍约半分钟（含两次增量构建；第一次构建探针另算）。每次运行都会对探针
和 dtcode 各走一遍 `cargo build`：新鲜时是不到一秒的空跑，换来的是「测的一定是
当前源码」——只在二进制缺失时才构建的话，改了 Rust 代码后跑的仍是旧程序。
失败时退出码为 1，输出形如：

```text
FAIL  startup 应包含 "Explorer ^J Panel"
      ● COMPLETED BUILD │ Explo er 0 │ Th me
      ▌ ┌ 执行模式 ─────────────────────────────
```

第一行是没满足的断言，下面是当时屏幕的最后几十行。

### 隔离

每个场景在 `%TEMP%\dt-tui-smoke-<pid>-<时间>\` 下有自己的 HOME、数据目录与工作区，
不读写真实的 `~/.dtcloud-code`。mock 模型只监听 `127.0.0.1` 的临时端口。需要 git
的场景会在工作区里建仓库，并配一个本地的裸远端（自动推送在非 master/main 分支上
才生效）。

## 场景

场景是 `SCENARIOS` 里的一个对象：

```js
{
  summary: "一句话说明（--list 用）",
  probe: "pty",                 // 或 "conhost"
  settleMs: 1000,               // 没有 until 的步骤固定等多久（默认 1500）
  untilTimeoutMs: 30_000,       // 每个 until 最多等多久（默认 30_000）
  expectExit: 0,                // 可选：要求 TUI 自己以这个码退出
  config: ["[ui]", "status_git = false"],   // 可选：追加到隔离 config.toml
  git: { ahead: 0, clean: true, remoteSubject: "提交标题" },
  //   ↑ 既是「准备带裸远端的仓库」的开关，也是跑完后对仓库状态的断言
  mock: { requests: 4, tools: ["write_file", "Bash"] },   // 对 mock 请求日志的断言
  steps: [
    { wait: 200, keys: "…", label: "状态命令", until: "本轮链" },
  ],
  expects: [
    { step: 2, contains: ["…"], lacks: ["…"], ownLines: [["甲", "乙"]], linePrefixes: ["┌ 执行模式", "└"] },
  ],
}
```

### 步骤

| 字段 | 含义 |
| --- | --- |
| `wait` | 发送按键前先等多少毫秒（默认 0） |
| `keys` | 按键，写法见下 |
| `label` | 输出里给这一块的屏幕分块用，场景内唯一 |
| `until` | 发送按键后轮询屏幕，直到某一行包含这段文本（或超时）。以 `!` 开头表示「等到它消失」。省略则固定等 `settleMs` |

按键写法（与 `probe/src/lib.rs` 的 `parse_keys` 一致）：普通字符原样；`\r` 回车、
`\t` Tab、`\e` Esc、`\x7f` 退格、`\x01`..`\x1a` Ctrl+字母、`\x1f` Ctrl+/、
`\x1b[A` / `\x1b[B` 上/下方向键、`\\` 反斜杠本身。在 JS 字符串里要写成 `"\\r"`。

写了 `until` 的步骤一定会被检查「真的等到了」：超时即失败，不会凑合往下走。

### 断言

| 键 | 语义 |
| --- | --- |
| `step` | `"startup"`（第一帧就绪后的屏幕）或步骤序号（从 1 起） |
| `contains` / `lacks` | 屏幕包含 / 不包含这段文本 |
| `ownLines` | 每组里的文字都在屏幕上，且没有任何一行同时含其中两段——用来断言「各自成行」 |
| `linePrefixes` | 存在以该前缀开头的行（先去掉行首空白）——用来断言输入框的顶边、侧边、底边都还在 |

断言的是屏幕原文，所以空格、标点、制表符都算数：「`自动驾驶: 关闭`」与
「`自动驾驶:关闭`」是两个不同的断言。

要给场景加需要模型参与的行为，先在 `mock-llm.mjs` 的 `route()` 里加一条路由
（按最后一条 user 消息里的关键词分发），再在场景里用能命中它的提问。

### 校准键位

改键位绑定、或怀疑某个键在某种终端下到达的形态时，用 `keyecho`：它与 dtcode
的 TUI 用同版本的 crossterm，把收到的每个事件原样打印（按下、松开、焦点都打）。

```bash
cd scripts/tui-smoke
cargo build --manifest-path probe/Cargo.toml
printf '0\t\\x1f\\r\tctrl-slash+enter\tbye\n' > "$TEMP/keys.txt"
probe/target/debug/tui-probe.exe --exe "$(pwd -W)/probe/target/debug/keyecho.exe" \
  --cwd "$(pwd -W)" --home "$TEMP/keyecho-home" --script "$TEMP/keys.txt" \
  --startup-until "keyecho ready" --until-timeout-ms 4000
```

`printf` 在 bash 里把 `\\x1f\\r` 写成脚本要的 `\x1f\r`。`keyecho` 最后一次事件
之后空闲 2.5 秒才打印 `bye` 退出，所以步骤的等待要给够 4 秒。同一个 Ctrl+/
在 ConPTY 下会看到 `Char('-') + SHIFT | CONTROL`；把探针换成
`probe/target/debug/conhost-probe.exe`（参数相同）就是传统控制台下的形态
（`Char('/') + CONTROL`）。探针的 `--exe` 可以指向任何交互式程序，不限于 dtcode。

## 门禁接入

- `node --test scripts/*.test.mjs`（quick/full 共通）：运行器的单测与场景结构校验。
- `cargo fmt --manifest-path scripts/tui-smoke/probe/Cargo.toml --all --check`（共通）。
- 探针 crate 的 clippy 与单测：只在 Windows 上跑（`quality-gate.sh` 按 `$OSTYPE`
  判断；`quality-gate.ps1` 本身就是 Windows 专用）。CI 是 Ubuntu，不跑这一项。
- `cargo deny`（full）：锁文件单独审计，配置用 [`probe/deny.toml`](probe/deny.toml)。
- 冒烟本身**不在门禁里**：它要构建调试版、起进程、跑真实时序，是改了 TUI 之后
  手动跑的检查（AGENTS.md「Rust 约定」里写了何时该跑）。

## 局限

- **不是真模型**：mock 按对话状态回放固定回复，验证的是链路与时序（工具调用
  能走通、自动驾驶真的提交并推送、审批后屏幕完整），不验证模型行为。模型相关
  的验证仍然需要真实 provider。
- **不是物理键盘**：探针验证不了键盘布局、IME、终端自身的按键映射。
- **时序**：断言都挂在 `until` 上而不是固定睡眠，但首轮启动、agent turn 的时长
  仍随机器负载变化；`untilTimeoutMs` 留了充足余量。
- **传统控制台的宽字符**：读出来每个汉字成对出现，探针把紧挨重复的非 ASCII
  字符折半再匹配（`fold_doubled_wide`）。屏幕上真有连写的相同汉字时会被误折，
  目前没有场景碰到。
- **孤儿进程**：探针异常退出或被运行器超时杀掉时，运行器会按它留下的 PID 文件
  （`--pid-file`）收掉被测进程；运行器自己被强行终止的情况收不了，可能留下一个
  隐藏的 `dtcode.exe`，任务管理器可见。

## 排查

- 某一步 `等待「…」` 超时：加 `--keep --verbose` 看那一帧屏幕到底是什么。多半是
  文案变了（断言要跟着改）或者功能真的坏了。
- `FAIL 探针异常退出（探针超时未结束）`：TUI 卡死到探针整体超时；现场目录里的
  `child.pid`、`mock.jsonl` 是线索。
- 探针行为诡异：每次运行都会重新构建探针，所以不该是旧二进制；仍不对就删掉
  `probe/target/` 再跑。
- 改了 `probe/Cargo.toml` 的依赖：先 `cargo build --manifest-path probe/Cargo.toml`
  让锁文件更新并一起提交（运行器用 `--locked` 构建，锁文件过期会直接报错）。
