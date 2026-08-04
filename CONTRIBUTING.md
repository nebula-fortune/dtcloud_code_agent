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
3. 在 `tool-builtin/src/lib.rs` 的 `all_builtins()` 注册
4. 写单元测试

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

## CI Release 与 Secrets

`.github/workflows/release.yml` 会在打 `v*.*.*` tag（或手动 `workflow_dispatch`）时自动构建 4 平台 CLI + 3 平台 Desktop 产物，并依次上传到 **GitHub Release** 和 **Gitee Release**（镜像）。

### 必需 Secrets

| Secret | 用途 | 来源 |
|---|---|---|
| `GITHUB_TOKEN` | GitHub Release 创建/上传 | GitHub Actions 自动注入（无需手动配） |
| `GITEE_TOKEN` | Gitee Release 创建/上传（镜像） | **需手动配置**，缺失时 release.yml 会 `::warning::` 跳过 Gitee 步骤 |

### 配置 `GITEE_TOKEN`

1. 打开 https://gitee.com/profile/personal_access_tokens → **生成新令牌**
2. 权限勾选：`projects`（仓库读写）+ `pull_requests`（按需）
3. 提交后将令牌粘到 GitHub 仓库的 **Settings → Secrets and variables → Actions → New repository secret**
   - Name: `GITEE_TOKEN`
   - Value: 上一步生成的令牌
4. 下次跑 release workflow 时会自动镜像到 https://gitee.com/dtcloud360/dtcloud_code_agent/releases

> **安全提示**：令牌只授必要权限，定期轮换；泄漏后在 Gitee 页面立刻 revoke。

### 手动触发 release

1. GitHub 仓库 → Actions → **Release** → Run workflow
2. 可选输入 `tag`（留空则取最近 tag）
3. 跑完后到 https://gitee.com/dtcloud360/dtcloud_code_agent/releases 验证镜像结果

### 本地交叉编译

Linux/macOS 上零 sudo 出 Windows 单文件 exe：

```bash
./scripts/build-windows.sh         # 编译 + 打包 zip
./scripts/build-windows.sh --no-pack  # 只编译
```

要求：本机有 `curl` 或 `python3`（脚本会自动选最快的下载路径）。