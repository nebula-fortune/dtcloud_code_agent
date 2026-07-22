//! Integration tests for permission policy decide() end-to-end.
//!
//! Exercises the public API exported from [`dtcloud_code_permission::policy`]:
//! `Decision`, `Rule`, `Policy`, `policy_from_config`, `policy_from_config_dual`.

use std::str::FromStr;

use dtcloud_code_permission::{
    policy_from_config, policy_from_config_dual, Decision, Policy, Rule,
};

// =========================================================================
// policy_from_config — mode fallback
// =========================================================================

#[test]
fn policy_from_config_allow模式() {
    let p = policy_from_config("allow", &[], &[], &[]);
    assert_eq!(p.mode, Decision::Allow);
}

#[test]
fn policy_from_config_deny模式() {
    let p = policy_from_config("deny", &[], &[], &[]);
    assert_eq!(p.mode, Decision::Deny);
}

#[test]
fn policy_from_config_ask模式() {
    let p = policy_from_config("ask", &[], &[], &[]);
    assert_eq!(p.mode, Decision::Ask);
}

#[test]
fn policy_from_config_未知模式回退ask() {
    let p = policy_from_config("who-knows", &[], &[], &[]);
    assert_eq!(p.mode, Decision::Ask);
}

#[test]
fn policy_from_config_单轴不设override() {
    // 单轴构造函数不应设置 edit_mode / bash_mode（升级兼容）
    let p = policy_from_config("ask", &[], &[], &[]);
    assert!(p.edit_mode.is_none(), "单轴不应设 edit_mode");
    assert!(p.bash_mode.is_none(), "单轴不应设 bash_mode");
}

// =========================================================================
// Policy::decide — priority order
// =========================================================================

#[test]
fn decide_优先级_deny高于ask高于allow() {
    let policy = Policy {
        mode: Decision::Allow,
        edit_mode: None,
        bash_mode: None,
        allow: vec![Rule::from_str("Bash(npm run:*)").unwrap()],
        ask: vec![Rule::from_str("Bash(ls)").unwrap()],
        deny: vec![Rule::from_str("Bash(rm:*)").unwrap()],
    };
    // deny 命中
    assert_eq!(policy.decide("Bash", false, "rm -rf tmp"), Decision::Deny);
    // ask 命中
    assert_eq!(policy.decide("Bash", false, "ls"), Decision::Ask);
    // allow 命中
    assert_eq!(policy.decide("Bash", false, "npm run dev"), Decision::Allow);
    // 无规则命中 → mode fallback (Allow)
    assert_eq!(policy.decide("Bash", false, "cargo build"), Decision::Allow);
}

#[test]
fn decide_只读工具默认allow_即使mode为deny() {
    let policy = policy_from_config("deny", &[], &[], &[]);
    // read_only 工具回退 Allow
    assert_eq!(policy.decide("read_file", true, ""), Decision::Allow);
    // 非只读工具用 mode fallback (Deny)
    assert_eq!(policy.decide("write_file", false, ""), Decision::Deny);
}

#[test]
fn decide_无规则时回退到mode() {
    let p = policy_from_config("ask", &[], &[], &[]);
    assert_eq!(p.decide("write_file", false, "x.rs"), Decision::Ask);
}

#[test]
fn decide_deny规则覆盖allow规则() {
    // 同一个调用既匹配 allow 又匹配 deny → deny 赢
    let policy = Policy {
        mode: Decision::Allow,
        edit_mode: None,
        bash_mode: None,
        allow: vec![Rule::from_str("Edit").unwrap()],
        ask: vec![],
        deny: vec![Rule::from_str("Edit(secrets/**)").unwrap()],
    };
    assert_eq!(
        policy.decide("Edit", false, "secrets/key.pem"),
        Decision::Deny
    );
    // deny 不命中的路径 → allow 命中
    assert_eq!(policy.decide("Edit", false, "src/main.rs"), Decision::Allow);
}

// =========================================================================
// Rule::matches — glob / prefix / exact / family
// =========================================================================

#[test]
fn rule_通配符匹配_docs目录() {
    let r = Rule::from_str("Edit(docs/**)").unwrap();
    assert!(r.matches("Edit", "docs/readme.md"));
    assert!(r.matches("Edit", "docs/sub/deep.md"));
    assert!(!r.matches("Edit", "src/main.rs"));
}

#[test]
fn rule_通配符匹配_src目录() {
    let r = Rule::from_str("Edit(src/**)").unwrap();
    assert!(r.matches("Edit", "src/main.rs"));
    assert!(r.matches("Edit", "src/lib/mod.rs"));
    assert!(!r.matches("Edit", "other/file.rs"));
}

#[test]
fn rule_精确匹配文件路径() {
    let r = Rule::from_str("Edit(src/main.rs)").unwrap();
    assert!(r.matches("Edit", "src/main.rs"));
    assert!(!r.matches("Edit", "src/other.rs"));
}

#[test]
fn rule_前缀匹配_bash命令() {
    let r = Rule::from_str("Bash(npm run:*)").unwrap();
    assert!(r.matches("Bash", "npm run dev"));
    assert!(r.matches("Bash", "npm run build --release"));
    assert!(!r.matches("Bash", "cargo build"));
}

#[test]
fn rule_工具名大小写不敏感() {
    let r = Rule::from_str("bash(ls)").unwrap();
    assert!(r.matches("Bash", "ls"));
    assert!(r.matches("bash", "ls"));
    assert!(r.matches("BASH", "ls"));
    assert!(!r.matches("Edit", "ls"));
}

#[test]
fn rule_无specifier匹配整个工具族() {
    let r = Rule::from_str("Bash").unwrap();
    assert!(r.matches("Bash", "anything"));
    assert!(r.matches("Bash", ""));
    assert!(r.matches("bash", "rm -rf /"));
}

#[test]
fn rule_空括号等同工具族规则() {
    let r = Rule::from_str("Tool()").unwrap();
    assert!(r.matches("Tool", "anything"));
}

#[test]
fn rule_bash_specifier与subject同步归一化() {
    // bash 的 subject 被 arity 归一化去 flag（`rm -rf /` → `rm`），
    // 规则 specifier 必须同样归一化，否则 deny 静默失效。
    let r = Rule::from_str("Bash(rm -rf:*)").unwrap();
    assert!(r.matches("Bash", "rm"));
    assert!(!r.matches("Bash", "ls"));
}

#[test]
fn rule_前缀规则git_push匹配() {
    let r = Rule::from_str("Bash(git push:*)").unwrap();
    assert!(r.matches("Bash", "git push"));
    assert!(!r.matches("Bash", "git"));
}

// =========================================================================
// Rule parsing — rejection cases
// =========================================================================

#[test]
fn rule_缺右括号应报错() {
    assert!(Rule::from_str("Bash(go test:*").is_err());
}

#[test]
fn rule_无括号的前缀规则应报错() {
    assert!(Rule::from_str("go test:*").is_err());
}

#[test]
fn rule_空前缀应报错() {
    assert!(Rule::from_str("Bash(:*)").is_err());
}

// =========================================================================
// policy_from_config_dual — dual-axis (Tier 5A: Auto Edit)
// =========================================================================

#[test]
fn dual_axis_edit_auto_bash_ask() {
    // ZCode "Auto Edit": edit 自动放行 + bash 仍需询问
    let p = policy_from_config_dual("ask", Some("allow"), Some("ask"), &[], &[], &[]);
    assert_eq!(p.mode, Decision::Ask);
    assert_eq!(p.edit_mode, Some(Decision::Allow));
    assert_eq!(p.bash_mode, Some(Decision::Ask));
    // edit 工具走 edit override
    assert_eq!(p.decide("edit", false, ""), Decision::Allow);
    // bash 工具走 bash override
    assert_eq!(p.decide("bash", false, ""), Decision::Ask);
}

#[test]
fn dual_axis_未知工具族走通用mode() {
    let p = policy_from_config_dual("deny", Some("allow"), None, &[], &[], &[]);
    // edit 走 override
    assert_eq!(p.decide("edit", false, ""), Decision::Allow);
    // bash 未设 override → 通用 mode (deny)
    assert_eq!(p.decide("bash", false, ""), Decision::Deny);
    // 未知族 → 通用 mode
    assert_eq!(p.decide("webfetch", false, ""), Decision::Deny);
}

#[test]
fn dual_axis_deny规则仍优先于axis_allow() {
    // deny list 永远优先，即使 edit=allow
    let deny = vec!["Edit(secrets/**)".to_string()];
    let p = policy_from_config_dual("ask", Some("allow"), None, &deny, &[], &[]);
    assert_eq!(p.decide("edit", false, "secrets/key.pem"), Decision::Deny);
    // deny 路径之外的 edit 仍自动放行
    assert_eq!(p.decide("edit", false, "src/main.rs"), Decision::Allow);
}

#[test]
fn dual_axis_bash_allow时命令自动放行() {
    let p = policy_from_config_dual("ask", None, Some("allow"), &[], &[], &[]);
    assert_eq!(p.decide("bash", false, "ls -la"), Decision::Allow);
    // edit 未设 override → 通用 mode (ask)
    assert_eq!(p.decide("edit", false, ""), Decision::Ask);
}

#[test]
fn dual_axis_read_only仍优先于axis() {
    // 即使 bash_mode=deny，只读工具仍应 Allow
    let p = policy_from_config_dual("deny", None, Some("deny"), &[], &[], &[]);
    assert_eq!(p.decide("read_file", true, ""), Decision::Allow);
}
