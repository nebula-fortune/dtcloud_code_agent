//! 编辑了 dt_frame 工作区文件后的校验提示。
//!
//! agent 在一轮编辑后默认注入“跑一下构建”的通用提示（`Agent::inject_verify_prompt`）。
//! dt_frame 有两类改动的陷阱不在编译期而在启动期，必须点名，否则模型会以为改了没生效：
//! - `static/*` 用 `include_str!` 编译期嵌入二进制，运行中的联调服务不会感知；
//! - `sql/init*.sql` 在启动时按“种子数据”标记切两段执行，DDL 幂等，但种子只在空库时写入。

use super::current_workspace;

/// 本轮编辑了 dt_frame 工作区内的文件时，返回替换通用提示的专用提示。
///
/// 不在 dt_frame 工作区内（或本轮没有编辑）返回 `None`，调用方回落到通用提示。
/// 含同步文件 IO（向上找工作区根）；每轮编辑最多调用一次。
pub fn verify_hint(files: &[String]) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    current_workspace()?;
    Some(hint_for(files))
}

/// [`verify_hint`] 的纯函数部分：已确认在 dt_frame 工作区内。
pub(crate) fn hint_for(files: &[String]) -> String {
    let (static_edited, sql_edited) = classify(files);
    compose(files, static_edited, sql_edited)
}

/// 本轮编辑是否触及 `dtadmin/static/` 与 `dtadmin/sql/`。
///
/// agent 记录的路径就是模型传入的原样字符串（相对/绝对、`/` 或 `\` 都有），
/// 先统一分隔符再看是否落在 dtadmin 的这两个目录下。
fn classify(files: &[String]) -> (bool, bool) {
    let normalized: Vec<String> = files.iter().map(|f| f.replace('\\', "/")).collect();
    let touched = |marker: &str| normalized.iter().any(|f| f.contains(marker));
    (touched("dtadmin/static/"), touched("dtadmin/sql/"))
}

fn compose(files: &[String], static_edited: bool, sql_edited: bool) -> String {
    let mut extra = String::new();
    if static_edited {
        extra.push_str(
            " static/* assets are embedded into the binary at compile time, so a running \
             dev server will NOT pick the change up — call dtframe_server(action=\"restart\") \
             before checking the UI.",
        );
    }
    if sql_edited {
        extra.push_str(
            " sql/init*.sql runs at boot: DDL is idempotent, but seed rows are only inserted \
             into an empty database — re-seed with dtframe_server(action=\"restart\", \
             reset_db=true) and keep the SQLite/MySQL/PostgreSQL variants in sync.",
        );
    }
    format!(
        "[SYSTEM: You edited {files} in a dt_frame workspace. Before finishing, verify your \
         changes work. Run: dtframe_validate(action=\"check\").{extra} \
         Do NOT start any long-running process that does not exit on its own — the dev \
         server belongs to the dtframe_server tool. If you find errors, fix them now.]",
        files = files.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_workspace_returns_none() {
        // 测试进程的 cwd 是本仓库：不是 dt_frame 工作区，回落到通用提示。
        let files = vec!["crates/dtadmin/static/app.js".to_string()];
        assert_eq!(verify_hint(&files), None);
        assert_eq!(verify_hint(&[]), None);
    }

    #[test]
    fn classify_normalises_separators_and_absolute_paths() {
        let (s, q) = classify(&[
            "D:\\ws\\crates\\dtadmin\\static\\app.js".to_string(),
            "crates/dtadmin/sql/init.sql".to_string(),
        ]);
        assert!(s && q);
        let (s, q) = classify(&[
            "crates/dtadmin/src/app.rs".to_string(),
            "crates/other/static/app.js".to_string(),
        ]);
        assert!(!s && !q);
    }

    #[test]
    fn compose_names_only_the_traps_that_were_touched() {
        let files = vec!["crates/dtadmin/src/business.rs".to_string()];
        let plain = compose(&files, false, false);
        assert!(plain.contains("dtframe_validate(action=\"check\")"));
        assert!(!plain.contains("compile time") && !plain.contains("empty database"));

        let with_static = compose(&files, true, false);
        assert!(with_static.contains("compile time"));
        assert!(with_static.contains("dtframe_server(action=\"restart\")"));
        assert!(!with_static.contains("empty database"));

        let with_sql = compose(&files, false, true);
        assert!(with_sql.contains("reset_db=true"));
        assert!(with_sql.contains("SQLite/MySQL/PostgreSQL"));
        assert!(!with_sql.contains("compile time"));
    }

    #[test]
    fn hint_for_keeps_the_verify_prompt_invariants() {
        // 与 DTCloud 分支、通用分支一致：点名校验入口，并禁止起长驻进程。
        let hint = hint_for(&[
            "crates/dtadmin/static/app.js".to_string(),
            "crates\\dtadmin\\sql\\init.sql".to_string(),
        ]);
        assert!(hint.starts_with("[SYSTEM: You edited "));
        assert!(hint.contains("in a dt_frame workspace"));
        assert!(hint.contains("compile time") && hint.contains("reset_db=true"));
        assert!(hint.contains("Do NOT start any long-running process"));
        assert!(hint.ends_with("fix them now.]"));
    }
}
