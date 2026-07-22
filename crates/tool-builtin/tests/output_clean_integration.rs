//! `output_clean::clean_bash_output` 密钥脱敏与文本清洗端到端测试。
//!
//! 该模块的 `mod output_clean` 已在 lib.rs 中改为 `pub mod`，因此
//! `clean_bash_output` 可在集成测试中被直接调用。验证：各种密钥被脱敏、
//! 普通文本不被改动、ANSI 控制字符被剥离。

use dtcloud_code_tool_builtin::output_clean::clean_bash_output;

#[test]
fn bearer_token_is_redacted() {
    let dirty = "Authorization: Bearer abcdefghijklmnop1234567890";
    let (out, cleaned) = clean_bash_output(dirty);
    assert!(out.contains("<redacted>"));
    assert!(!out.contains("abcdefghijklmnop1234567890"));
    assert!(out.contains("Bearer"));
    let _ = cleaned;
}

#[test]
fn openai_api_key_is_redacted() {
    let dirty = "OPENAI_API_KEY=sk-01234567890123456789012abc";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-openai-key>"));
    assert!(!out.contains("sk-01234567890123456789012abc"));
}

#[test]
fn anthropic_key_is_redacted_before_openai_rule() {
    // sk-ant- 前缀必须优先于 sk- 规则匹配，否则会被误吞。
    let dirty = "ANTHROPIC_API_KEY=sk-ant-01234567890123456789012abc";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-anthropic-key>"));
    assert!(!out.contains("sk-ant-01234567890123456789012abc"));
}

#[test]
fn github_token_is_redacted() {
    let dirty = "GITHUB_TOKEN=ghp_01234567890123456789";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-gh-token>"));
    assert!(!out.contains("ghp_01234567890123456789"));
}

#[test]
fn aws_access_key_is_redacted() {
    let dirty = "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-aws-key>"));
    assert!(!out.contains("AKIAIOSFODNN7EXAMPLE"));
}

#[test]
fn slack_token_is_redacted() {
    let dirty = "SLACK_TOKEN=xoxb-01234567890123";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-slack-token>"));
    assert!(!out.contains("xoxb-01234567890123"));
}

#[test]
fn jwt_is_redacted() {
    let jwt = "eyJaaaaaaaaaaaa.eyJbbbbbbbbbb.cccccccccccc";
    let dirty = format!("auth token: {jwt}");
    let (out, _) = clean_bash_output(&dirty);
    assert!(out.contains("<redacted-jwt>"));
    assert!(!out.contains(jwt));
}

#[test]
fn pem_private_key_block_is_redacted() {
    let dirty =
        "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA...\n-----END RSA PRIVATE KEY-----";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-pem-block>"));
    assert!(!out.contains("MIIEowIBAAKCAQEA"));
}

#[test]
fn generic_api_key_value_is_redacted() {
    let dirty = "api_key=abcdefghijklmn12";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("api_key=<redacted>"));
    assert!(!out.contains("abcdefghijklmn12"));
}

#[test]
fn plain_text_is_not_modified() {
    // 纯文本无噪声，清洗不应缩小输出，never-worse 门应回退原文。
    let plain = "all quiet on the western front\nsecond line";
    let (out, cleaned) = clean_bash_output(plain);
    assert!(!cleaned, "纯文本不应被标记为已清洗");
    assert_eq!(out, plain);
}

#[test]
fn empty_input_returns_empty() {
    let (out, cleaned) = clean_bash_output("");
    assert_eq!(out, "");
    assert!(!cleaned);
}

#[test]
fn ansi_color_codes_are_stripped() {
    let dirty = "\x1b[32mOK\x1b[0m";
    let (out, cleaned) = clean_bash_output(dirty);
    assert!(cleaned);
    assert_eq!(out, "OK");
}

#[test]
fn ansi_escape_osc_hyperlink_is_stripped() {
    let dirty = "\x1b]8;;https://x.example\x07click\x1b]8;;\x07";
    let (out, _) = clean_bash_output(dirty);
    assert_eq!(out, "click");
}

#[test]
fn multiple_secret_types_in_single_output_all_redacted() {
    // 同一段输出含多种密钥，应全部脱敏。
    let dirty = "export OPENAI_API_KEY=sk-01234567890123456789012abc\nBearer abcdefghijklmnop1234567890\naws: AKIAIOSFODNN7EXAMPLE";
    let (out, _) = clean_bash_output(dirty);
    assert!(out.contains("<redacted-openai-key>"));
    assert!(out.contains("<redacted>"));
    assert!(out.contains("<redacted-aws-key>"));
    assert!(!out.contains("sk-01234567890123456789012abc"));
    assert!(!out.contains("AKIAIOSFODNN7EXAMPLE"));
}

#[test]
fn long_line_is_elided_with_marker() {
    let long = "x".repeat(600);
    let dirty = format!("header\n{long}\nfooter");
    let (out, cleaned) = clean_bash_output(&dirty);
    assert!(cleaned);
    assert!(out.contains("header"));
    assert!(out.contains("footer"));
    assert!(out.contains("<elided"));
    assert!(!out.contains(&"x".repeat(600)));
}
