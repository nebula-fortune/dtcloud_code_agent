---
name: dtframe-setup
description: 从零搭建 dt_frame 开发环境（工具链检查、取得工作区、可选本地真库、首次构建与回归）
user-invocable: true
argument-hint: "[check|init|new|regression] [--name 项目名]"
---

# dt_frame 环境搭建

用户给定的入参：$ARGUMENTS
（没有指定时按 `check` 处理：先自检，缺什么补什么。）

## 1. 前置条件

| 需要 | 怎么确认 | 缺了怎么办 |
|---|---|---|
| Rust 工具链（stable） | `cargo --version`、`rustc --version` | 安装 rustup；CI 用 stable，1.82 起可编译 |
| Git | `git --version` | 安装 Git |
| PowerShell 5 及以上（仅 Windows） | 仓库的 `.ps1` 脚本用到 | Windows 自带 |

本地真库是**可选**的，只有对应的集成测试会用到。仓库文档约定的便携版安装位置是 `D:/dt-local`：

| 服务 | 地址 | 目录 |
|---|---|---|
| MySQL 8 | 127.0.0.1:3307 | `D:/dt-local/mysql8` |
| PostgreSQL 16 | 127.0.0.1:5433 | `D:/dt-local/pgsql` |
| Redis 5 | 127.0.0.1:6379 | `D:/dt-local/redis` |

真库不可达时相关测试自动跳过，不会失败。重启机器后这些服务要手动启动；
`scripts/regression.ps1 -WithServices` 会按上表的位置尝试自动拉起。

## 2. 取得工作区

dtadmin 没有插件或扩展机制，业务代码写在 dt_frame 工作区检出的 `crates/dtadmin` 内。
所以“一个项目”就是一份 dt_frame 工作区检出，而不是依赖它的空项目。

| 情况 | 做法 |
|---|---|
| 已有检出 | 在它的根目录运行 `dtcode init dtframe` |
| 新建项目 | `dtcode new dtframe <name>`：把 dt_frame 克隆到新目录，作为项目起点 |

`dtcode init dtframe` 会检测工作区与工具链、按需生成 `AGENTS.md`、可选创建第一个业务模块，
并询问是否把上游参考源码克隆到 `~/.dtcloud-code/dtframe/`。参考源码只供查阅，不参与工作区判定；
之后用 `dtcode update dtframe` 更新，`dtcode update dtframe --check` 只看不改。

## 3. 首次构建与回归

```
cargo check --workspace        # 最快的全量类型检查
cargo test -p dtadmin          # 业务后台的测试
cargo test --workspace         # 全量测试，约 5 分钟
powershell -ExecutionPolicy Bypass -File scripts/regression.ps1 -WithServices    # 一键回归
```

提交前的约定：全量 `cargo test --workspace` 连跑两遍都通过（并行下偶发的问题一遍可能漏掉）。

## 4. 起联调服务

`dtframe_server(action="start")`，或手工运行 `scripts/start-ui.ps1`。细节与重启时机见技能 `dtframe-server`。

## 5. 自检清单

逐项确认，任何一项不过就先解决它：

- [ ] `cargo --version` 有输出
- [ ] 工作区根有 `Cargo.toml` 和 `crates/dtadmin/`
- [ ] `dtframe_modules(action="list")` 能列出内置的业务模块
- [ ] `dtframe_validate(action="check")` 通过
- [ ] `dtframe_server(action="status")` 显示可访问

环境就绪后，开发业务模块加载技能 `dtframe-module`。
