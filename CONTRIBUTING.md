# Contributing

感谢你关注 dtcloud-code（DeepSeek-Rust）项目！

## 项目结构

```
dtcloud-code/
├── crates/
│   ├── core/              # 核心 trait、agent 循环、session、skills
│   ├── cli/               # CLI 入口、TUI、chat、serve
│   ├── config/            # TOML 配置解析
│   ├── memory/            # 持久记忆（SQLite + FTS5）
│   ├── permission/        # 权限门控、sandbox、policy、identity
│   ├── plugin/            # MCP 插件加载
│   ├── provider-openai/   # OpenAI 兼容 provider（DeepSeek/GLM/Qwen）
│   ├── provider-claude/   # Anthropic Messages API provider
│   ├── secrets/           # 密钥管理（keyring 回退）
│   ├── tool-builtin/      # 内置工具（18+ 个）
│   └── tool-codegraph/    # 代码图谱工具（LSP、repo map）
├── .atomcode/             # AtomCode 本地配置（skills/commands/hooks）
└── ROADMAP.md             # 对标进展跟踪
```

## 依赖方向

```
core ← config ← cli
  ↑        ↑
  ├── permission
  ├── provider-openai / provider-claude
  ├── tool-builtin (← core)
  ├── tool-codegraph (← core)
  ├── memory
  ├── secrets
  └── plugin
```

**关键规则**：`permission` 和 `config` 不能引用 `core`（依赖方向是反向的）。如果需要在两处共享同一逻辑，在 `core` 中定义，在 `config` 中镜像一份（手动同步，见 `config/src/types.rs` 中的 `HookConfig` 模式）。

## 开发流程

### 1. 分支策略

- `master` 是稳定分支，直接推送
- 功能开发、bug 修复直接在 master 上提交
- 提交前必须跑通 CI gate

### 2. 提交前检查

```bash
cargo fmt --all --check           # 格式化检查
cargo clippy --all-targets -- -D warnings  # 零 warning 策略
cargo test --workspace            # 全量测试
```

### 3. 提交信息规范

- 首行用英语，描述变更类型 + 简短说明
- 正文用中文说明动机和影响
- 结尾必须有：
  ```
  Co-Authored-By: AtomCode (deepseek-v4-flash) <noreply@atomgit.com>
  ```

### 4. 测试要求

- 新功能必须有单元测试
- Provider crate 用 `wiremock` 做集成测试
- 测试命名：`test_<功能描述>`（snake_case）
- 不要用 `#[ignore]` 跳过测试——修复问题而非隐藏

## 代码风格

- Rust 2021 edition
- 公开项必须有 `///` 文档注释
- 错误类型用 `thiserror`（库）或 `anyhow`（应用）
- 用户输入路径的代码**绝不 panic**——用 `eprintln!` + return
- `unwrap()`/`expect()` 仅限测试代码
- `unreachable!()`/`todo!()` 视为代码债

## 新增 Provider

1. 新建 `crates/provider-<name>/` crate
2. 实现 `core::provider::Provider` trait
3. 在 `Cargo.toml` 加入 workspace members + dependencies
4. 在 4 处注册点加 `register()` 调用：
   - `cli/src/commands/mod.rs`
   - `cli/src/commands/chat/mod.rs` ×2
   - `cli/src/commands/serve.rs`
5. 用 `wiremock` 写 SSE 集成测试
6. 参考 `provider-openai` 和 `provider-claude` 的协议差异

## 新增工具

1. 新建 `crates/tool-builtin/src/<name>.rs`
2. 实现 `Tool` trait（`name`/`schema`/`execute`）
3. 在 `tool-builtin/src/lib.rs` 的 `all_builtins_with_sandbox()` 注册
4. 写单元测试，并同步 `test_all_builtins_count` 的数量断言与 README 里的工具计数

## 新增技能

1. 在 `builtin_skills/<name>/` 放一份 `SKILL.md`。整目录在编译期嵌入，没有注册表要改
2. frontmatter 只支持单行 `key: value`（解析器不是真正的 YAML）：
   `name`、`description`、`user-invocable`、`argument-hint`
3. 慎用 `allowed-tools`：它是本轮对话的硬白名单，会拦下正文要求调用的工具
4. 正文是模板，不是纯文本：`$ARGUMENTS`、`$数字`、`${CLAUDE_*}` 会被替换；
   感叹号紧跟反引号开始 shell 注入，到下一个反引号结束——行内代码里以 `!` 结尾的
   宏名就会触发
5. 在 `crates/core/src/skills/tests.rs` 补名称与元数据断言

## 新增底座

DTCloud 与 dt_frame 的运行时集成分别在 `crates/core/src/dtcloud/` 与 `crates/core/src/dtframe/`。
两者的差别在“认谁”：DTCloud 是全局托管克隆，dt_frame 按当前工作区判定。受管组件的
update / pin 逻辑在 `dtcloud/` 里，`dtframe` 只是对它的薄封装。新增底座时对照 `dtframe`
的层次：检测、上下文、技能、工具、CLI 命令、Desktop 面板。

## 文档

- **AGENTS.md** — 项目工作记忆，每次里程碑后更新
- **ROADMAP.md** — 对标（AtomCode 等 7 家）进展跟踪
- **README.md** — 用户视角的功能介绍
- 代码中的 `///` 文档必须与实现同步

## 提交 PR

由于本项目是单分支开发，直接推送 `master`。推送前请确保：

- [ ] `cargo fmt --all --check` 通过
- [ ] `cargo clippy --all-targets -- -D warnings` 零 warning
- [ ] `cargo test --workspace` 全量通过
- [ ] 新功能有测试覆盖
- [ ] 公开 API 有文档注释
- [ ] AGENTS.md 的「最近进度」已更新

## AtomGit 发布

项目主仓为 [AtomGit](https://atomgit.com/zyfsz/dtcloud_code_agent)。发布前必须在本地完成 Rust 格式检查、Clippy、全量测试，以及前端 lint、构建、覆盖率和包体预算检查。

所有改动通过功能分支和 AtomGit PR 合并，禁止直接向 `master` 提交。提交 PR 前运行 `npm run quality:quick`，高风险改动运行 `npm run quality:full`，正式发布运行 `npm run quality:release`。自动化环境可通过 `npm run atomgit:pr -- <create|get|merge>` 管理 PR；令牌优先读取 `ATOMGIT_TOKEN`，未设置时使用 Git credential helper，任何路径都不会打印令牌。

### 发布版本

1. 更新 workspace、前端和 Desktop 的版本号，并运行 `node scripts/check-release-version.mjs`。
2. 首次启用时在 AtomGit 创建独立的 `updates` 分支；该分支只存放自动更新清单，不直接修改受保护的 `master`。
3. 在自动化环境配置 `ATOMGIT_USERNAME`、`ATOMGIT_TOKEN`、`TAURI_SIGNING_PRIVATE_KEY` 和可选的 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。Token 需要创建 Release、上传附件及写入 `updates` 分支的权限；签名私钥必须与 `desktop/src-tauri/tauri.conf.json` 内置公钥匹配。
4. 将 AtomGit 仓库接入 GitHub Actions 兼容 runner（或在现有流水线调用下述发布脚本），完成上述质量门禁，然后创建并推送形如 `v0.6.0` 的 tag。`.github/workflows/release.yml` 会自动构建四个平台的 CLI 和三个平台的 Desktop，生成 `SHA-256SUMS` 和统一 `latest.json`，先上传不可变的版本 Release，成功后再更新 `updates` 分支。

发布脚本与 CI 解耦，也可在其他流水线或本地发布机复用：

```bash
npm run release:manifest -- --version v0.7.0 --artifacts artifacts
npm run release:publish -- --version v0.7.0 --artifacts artifacts --target "$(git rev-parse HEAD)"
npm run release:channel -- --version v0.7.0 --manifest artifacts/latest.json --branch updates
```

Desktop 启动三秒后从固定的 AtomGit raw 地址读取 `updates/latest.json`，发现新版本后提示客户；客户确认后自动下载、验签、安装并重启。`latest.json` 和对应的 `.sig` 缺失时发布流水线会失败，不会发布无法安装的更新。

CLI 使用同一清单的 `cli` 字段选择当前平台安装包，下载后校验 SHA-256，再原子替换可执行文件。客户无需配置访问令牌；可用 `DTCODE_UPDATE_MANIFEST_URL` 和 `DTCODE_UPDATE_DOWNLOAD_BASE` 覆盖企业镜像。发布用的 `ATOMGIT_TOKEN` 只存在于自动化环境，不得提交到仓库。

### 本地交叉编译

Linux/macOS 上零 sudo 出 Windows 单文件 exe：

```bash
./scripts/build-windows.sh         # 编译 + 打包 zip
./scripts/build-windows.sh --no-pack  # 只编译
```

要求：本机有 `curl` 或 `python3`（脚本会自动选最快的下载路径）。
