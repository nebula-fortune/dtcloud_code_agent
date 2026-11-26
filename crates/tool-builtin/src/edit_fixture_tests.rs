//! fixture harness——omp「测试即规范」的最小落地（RFC batch8 S1）。
//!
//! 用例定义在 `tests/edit_fixtures/*.json`（数据与代码分离，一个 JSON 一个
//! 场景，天然可移植）。每个用例断言五层：
//!
//! 1. **错误文案**：`expect.error` 为正则；`^…$` 包裹时整串匹配，否则子串匹配；
//! 2. **结果文本**：`expect.result` 同上（成功用例）；
//! 3. **落盘字节**：`expect.files_after` 逐文件比字节（`null` = 不变）；
//! 4. **写盘次数**：变更文件计数 == `expect.writes`（错误路径必须为 0）；
//! 5. **删除清单**：除 `expect.deleted` 外，暂存文件全部仍存在。
//!
//! 占位符：`{{文件名}}` → 暂存绝对路径；`{{tag:文件名}}` → 该文件当前
//! content-tag（4+ hex，与 `read_file` 尾标同格式）；`{{stale_tag:文件名}}`
//! → 翻转末位的 tag（必然失配）。`kind: "ctor"` 的用例直接调
//! `tool_errors` 构造器，覆盖不经工具暴露的 kind（sandbox_denied 等）。

use crate::apply_patch::ApplyPatch;
use crate::edit_file::EditFile;
use dtcloud_code_core::content_tag::file_tag;
use dtcloud_code_core::error::CoreError;
use dtcloud_code_core::tool::Tool;
use dtcloud_code_core::tool_errors;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(serde::Deserialize)]
struct FixtureCase {
    name: String,
    /// "tool"（执行工具）或 "ctor"（直调构造器）。
    kind: String,
    /// 工具名（kind=tool）："edit_file"（默认）或 "apply_patch"。
    #[serde(default)]
    tool: Option<String>,
    /// 暂存文件（相对名 → 内容）。
    #[serde(default)]
    files: BTreeMap<String, String>,
    /// 工具入参（kind=tool）。
    #[serde(default)]
    args: Option<Value>,
    /// 构造器名（kind=ctor）。
    #[serde(default)]
    ctor: Option<String>,
    /// 构造器入参（kind=ctor）。
    #[serde(default)]
    ctor_args: Option<Value>,
    expect: Expectation,
}

#[derive(serde::Deserialize)]
struct Expectation {
    /// 错误文案正则：`^…$` 整串匹配，否则子串匹配。None = 必须成功。
    #[serde(default)]
    error: Option<String>,
    /// 追加错误子串断言（全部必须命中）。用于包含路径相关 hex tag 等
    /// 非确定片段的长文案：主 pattern 锁前缀，这里分段锁关键句。
    #[serde(default)]
    error_contains: Vec<String>,
    /// 结果文本正则（同匹配规则）。None = 不校验。
    #[serde(default)]
    result: Option<String>,
    /// 期望落盘字节：文件名 → 内容；`null` = 与暂存一致。
    #[serde(default)]
    files_after: BTreeMap<String, Option<String>>,
    /// 变更文件计数。
    #[serde(default)]
    writes: usize,
    /// 允许消失的文件。
    #[serde(default)]
    deleted: Vec<String>,
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("edit_fixtures")
}

fn load_cases() -> Vec<FixtureCase> {
    let dir = fixture_dir();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read fixture dir {}: {e}", dir.display()))
        .filter_map(|entry| {
            let path = entry.expect("fixture dir entry").path();
            (path.extension().is_some_and(|ext| ext == "json"))
                .then(|| path.file_name().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    names
        .iter()
        .map(|name| {
            let raw = std::fs::read_to_string(dir.join(name))
                .unwrap_or_else(|e| panic!("read fixture {name}: {e}"));
            serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse fixture {name}: {e}"))
        })
        .collect()
}

/// 展开占位符：`{{文件名}}` / `{{tag:文件名}}` / `{{stale_tag:文件名}}`。
fn substitute(value: &mut Value, staged: &BTreeMap<String, (PathBuf, String)>) {
    match value {
        Value::String(text) => {
            for (name, (path, content)) in staged {
                let token = format!("{{{{{name}}}}}");
                if text.contains(&token) {
                    *text = text.replace(&token, &path.to_string_lossy());
                }
                let tag_token = format!("{{{{tag:{name}}}}}");
                if text.contains(&tag_token) {
                    let tag = file_tag(&path.to_string_lossy(), content);
                    *text = text.replace(&tag_token, &format!("{tag:04X}"));
                }
                let stale_token = format!("{{{{stale_tag:{name}}}}}");
                if text.contains(&stale_token) {
                    let tag = file_tag(&path.to_string_lossy(), content);
                    *text = text.replace(&stale_token, &format!("{:04X}", tag ^ 1));
                }
            }
        }
        Value::Object(map) => {
            for (_, v) in map.iter_mut() {
                substitute(v, staged);
            }
        }
        Value::Array(items) => {
            for v in items.iter_mut() {
                substitute(v, staged);
            }
        }
        _ => {}
    }
}

/// 正则断言：`^…$` 整串匹配，否则子串匹配。
fn assert_matches(pattern: &str, actual: &str, label: &str, case: &str) {
    let ok = if pattern.starts_with('^') && pattern.ends_with('$') {
        Regex::new(pattern)
            .unwrap_or_else(|e| panic!("bad regex in fixture {case}: {e}"))
            .is_match(actual)
    } else {
        actual.contains(pattern)
    };
    assert!(
        ok,
        "{case}: {label} mismatch\npattern: {pattern}\nactual: {actual}"
    );
}

fn unique_temp_root(case: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "dtcloud-edit-fixtures-{}-{}-{}",
        std::process::id(),
        case,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("create fixture temp root");
    root
}

async fn run_tool_case(case: &FixtureCase) {
    let args = case
        .args
        .clone()
        .unwrap_or_else(|| panic!("{}: tool case requires args", case.name));
    let root = unique_temp_root(&case.name);

    let mut staged: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    for (name, content) in &case.files {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("stage parent dir");
        }
        std::fs::write(&path, content).expect("stage fixture file");
        staged.insert(name.clone(), (path, content.clone()));
    }

    let mut args = args;
    substitute(&mut args, &staged);

    let outcome: Result<String, CoreError> = match case.tool.as_deref().unwrap_or("edit_file") {
        "edit_file" => EditFile::new().execute(args).await,
        "apply_patch" => ApplyPatch.execute(args).await,
        other => panic!("{}: unsupported tool {other}", case.name),
    };

    verify_expectations(case, &staged, outcome);
    let _ = std::fs::remove_dir_all(&root);
}

fn run_ctor_case(case: &FixtureCase) {
    let ctor = case
        .ctor
        .as_deref()
        .unwrap_or_else(|| panic!("{}: ctor case requires ctor", case.name));
    let args = case
        .ctor_args
        .clone()
        .unwrap_or_else(|| panic!("{}: ctor case requires ctor_args", case.name));

    let string_arg = |key: &str| -> String {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{}: ctor_args.{key} must be a string", case.name))
            .to_owned()
    };

    let err: CoreError = match ctor {
        "sandbox_denied" => tool_errors::sandbox_denied(&string_arg("path"), string_arg("reason")),
        "invalid_patch" => tool_errors::invalid_patch(string_arg("reason")),
        "file_not_found" => tool_errors::file_not_found(&string_arg("path")),
        "loop_guard_block" => {
            tool_errors::loop_guard_block(&string_arg("tool"), &string_arg("guidance"))
        }
        "write_failure" => tool_errors::write_failure(&string_arg("path"), string_arg("source")),
        other => panic!("{}: unknown ctor {other}", case.name),
    };

    if let Some(pattern) = &case.expect.error {
        assert_matches(pattern, &err.to_string(), "error", &case.name);
    } else {
        panic!("{}: ctor case must expect an error", case.name);
    }
}

fn verify_expectations(
    case: &FixtureCase,
    staged: &BTreeMap<String, (PathBuf, String)>,
    outcome: Result<String, CoreError>,
) {
    match outcome {
        Err(err) => {
            let pattern =
                case.expect.error.as_deref().unwrap_or_else(|| {
                    panic!("{}: expected success but got error: {err}", case.name)
                });
            assert_matches(pattern, &err.to_string(), "error", &case.name);
            for frag in &case.expect.error_contains {
                assert!(
                    err.to_string().contains(frag),
                    "{}: error missing fragment\nfragment: {frag}\nactual: {}",
                    case.name,
                    err
                );
            }
        }
        Ok(text) => {
            assert!(
                case.expect.error.is_none(),
                "{}: expected error but tool succeeded: {text}",
                case.name
            );
            if let Some(pattern) = &case.expect.result {
                assert_matches(pattern, &text, "result", &case.name);
            }
        }
    }

    // 第 3/4/5 层：落盘字节、写盘次数、删除清单。
    let mut writes = 0usize;
    for (name, (path, original)) in staged {
        let current = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("{}: re-read {name}: {e}", case.name));
        if current != *original {
            writes += 1;
        }
        if let Some(Some(expected)) = case.expect.files_after.get(name) {
            assert_eq!(
                current, *expected,
                "{}: bytes on disk differ for {name}",
                case.name
            );
        }
        if !case.expect.deleted.contains(name) {
            assert!(path.exists(), "{}: {name} vanished unexpectedly", case.name);
        }
    }
    for name in &case.expect.deleted {
        let path = staged
            .get(name)
            .unwrap_or_else(|| panic!("{}: deleted lists unknown file {name}", case.name))
            .0
            .clone();
        assert!(!path.exists(), "{}: {name} should be deleted", case.name);
    }
    assert_eq!(
        writes, case.expect.writes,
        "{}: write count mismatch",
        case.name
    );
}

#[tokio::test]
async fn edit_fixture_harness_runs_all_cases() {
    for case in load_cases() {
        match case.kind.as_str() {
            "tool" => run_tool_case(&case).await,
            "ctor" => run_ctor_case(&case),
            other => panic!("{}: unknown fixture kind {other}", case.name),
        }
    }
}
