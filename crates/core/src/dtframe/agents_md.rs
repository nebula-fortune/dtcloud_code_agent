//! dt_frame 工作区的 AGENTS.md 生成（`dtcode init dtframe`）。
//!
//! dt_frame 自己的检出带有一份手写的 AGENTS.md，那份才是权威。这里只在工作区没有
//! AGENTS.md（或用户加 `--force`）时兜底生成一份：只留必须常驻的约定，细节都指向内置技能。

/// 生成 dt_frame 工作区的 AGENTS.md。
#[must_use]
pub fn generate_dtframe_agents_md() -> String {
    let mut out = String::new();
    out.push_str("# dt_frame 项目约定\n\n");
    out.push_str(
        "> 本文件由 `dtcode init dtframe` 自动生成，编辑它以匹配项目的具体约定。\n\
         >\n\
         > 详细流程、代码模板与踩坑清单见内置技能 `dtframe-module`\
         （联调服务 `dtframe-server`，环境搭建 `dtframe-setup`）。\n\n",
    );

    out.push_str("## 技术栈\n\n");
    out.push_str(
        "- **框架**: dt_frame（GoFrame v2 的 Rust 复刻，`dt*` 前缀的 crate）+ `dtadmin` 管理后台\n\
         - **语言**: Rust（stable，1.82 起可编译）\n\
         - **数据库**: SQLite 开箱即用；MySQL、PostgreSQL 由驱动 crate 提供\n\
         - **前端**: 内置单页 UI（`crates/dtadmin/static/`，编译期嵌入二进制）\n\n",
    );

    out.push_str("## 项目结构\n\n");
    out.push_str(
        "- `Cargo.toml` — workspace；所有内部依赖的版本集中在 `[workspace.dependencies]`\n\
         - `crates/dt*` — 框架的各个 crate\n\
         - `crates/dtadmin/` — 管理后台，**业务代码写在这里**\n\
         - `crates/dtadmin/src/app.rs` — 应用组装与路由注册\n\
         - `crates/dtadmin/src/web.rs` — 响应与请求工具\n\
         - `crates/dtadmin/static/` — 单页 UI 的三个文件\n\
         - `crates/dtadmin/sql/init*.sql` — 建表与种子（SQLite / MySQL / PostgreSQL 三套）\n\
         - `crates/dtadmin/tests/` — 集成测试\n\n",
    );

    out.push_str("## 常用命令\n\n");
    out.push_str("```bash\n");
    out.push_str("cargo check --workspace                      # 最快的全量类型检查\n");
    out.push_str("cargo test -p dtadmin                        # 业务后台的测试\n");
    out.push_str("cargo test --workspace                       # 全量测试，约 5 分钟\n");
    out.push_str(
        "powershell -ExecutionPolicy Bypass -File scripts/regression.ps1 -WithServices   # 一键回归\n",
    );
    out.push_str("```\n\n");
    out.push_str(
        "联调服务用 `dtframe_server` 工具，或 `scripts/start-ui.ps1`。\
         不要手工 `cargo run -p dtadmin --bin dtadmin-server`：\
         它用工作区默认的构建目录，服务运行期间会锁住构建产物。\n\n",
    );

    out.push_str("## 代码约定（必须遵守）\n\n");
    for rule in [
        "handler 写库统一走 `crate::web::m(db, table)`；写库的键用 camelCase，`where_eq` 的列名用 snake_case",
        "路由：具体路径必须注册在 `:id` 参数路由之前",
        "`fail()` 返回 HTTP 200 + JSON `{\"code\":500}`：测试断言查 JSON 的 code，不是 HTTP 状态码",
        "分页默认值用 `if <= 0` 给，不要 `clamp`",
        "写操作入口的参数校验用 `#[derive(Validate)]`，调用 `.validate()` 前 `use dtvalid::Validate as _;`",
        "前端 `static/style.css` 的颜色一律用 `var(--xxx)` 主题变量",
        "改完 `static/*` 或 `sql/init*.sql` 必须重启联调服务",
        "crate 一律 `dt` 前缀；对应 gf 包路径的注释保留 `gf: xxx` 形式",
    ] {
        out.push_str("- ");
        out.push_str(rule);
        out.push('\n');
    }

    out.push_str("\n## 业务模块\n\n");
    out.push_str(
        "dtadmin 没有插件或扩展机制。一个业务模块 = 1 个新文件 + 4 处插入：\n\n\
         1. `crates/dtadmin/src/{group}_{name}.rs` — handler\n\
         2. `src/lib.rs` — `pub mod {group}_{name};`\n\
         3. `src/app.rs` — 路由注册\n\
         4. `static/app.js` — `PAGES['{group}/{name}/index'] = makeCrud({...})`\n\
         5. `sql/init*.sql` 三套 — 建表（放在“种子数据”标记**之前**）与菜单种子\n\n\
         用 `dtframe_scaffold` 生成骨架，再用 `dtframe_validate` 校验。\
         参考实现：`crates/dtadmin/src/business.rs`。\n\n",
    );

    out.push_str("## 测试\n\n");
    out.push_str(
        "- 接口层用 `spawn_admin()` + `login()` + `authed()` 起真实服务走 HTTP（`crates/dtadmin/tests/admin.rs`）\n\
         - 进程级全局单例被并行测试共享：断言用增量下限，不要断言精确数量\n\
         - 依赖真库（MySQL 3307 / PostgreSQL 5433 / Redis 6379）的测试在服务不可达时自动跳过\n\n",
    );

    out.push_str("## 提交前\n\n");
    out.push_str(
        "- `cargo test --workspace` 连跑两遍都通过（并行下偶发的问题一遍可能漏掉）\n\
         - `node --check crates/dtadmin/static/app.js`\n\n",
    );

    out.push_str("## 不要做的事\n\n");
    out.push_str(
        "- 这是 Rust 项目：不要套用 DTCloud / Odoo 的 Python、ORM、XML 约定\n\
         - 不要用默认配置在仓库根目录起服务：默认库是已提交的 `dtadmin.db`\n\
         - 不要把 `.ps1` 脚本存成无 BOM 的 UTF-8（PowerShell 5 下中文乱码）\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_agents_md_keeps_only_the_must_know_rules() {
        let md = generate_dtframe_agents_md();
        assert!(md.starts_with("# dt_frame 项目约定"));
        assert!(md.contains("`dtcode init dtframe` 自动生成"));
        for required in [
            "m(db, table)",
            "`:id`",
            "{\"code\":500}",
            "#[derive(Validate)]",
            "种子数据",
            "dtframe_scaffold",
            "dtframe_validate",
            "dtframe_server",
            "dtframe-module",
            "cargo test --workspace",
        ] {
            assert!(md.contains(required), "AGENTS.md missing {required:?}");
        }
    }
}
