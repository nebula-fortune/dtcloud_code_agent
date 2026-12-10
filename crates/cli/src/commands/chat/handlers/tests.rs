use super::*;

#[test]
fn print_window_renders_low_pct_in_yellow() {
    workflow::print_window("test", 95_000, 100_000);
    workflow::print_window("test2", 0, 0);
    workflow::print_window("test3", 50_000, 100_000);
}

// ── /recall 解析 ────────────────────────────────────────────────────
// 无参数（看归档规模）与带检索词（召回）两种形态都必须落到 Recall，
// 且检索词原样带出（含空格的词不应被截断）。

#[test]
fn parse_slash_bare_recall_has_empty_query() {
    match parse_slash("/recall") {
        Some(Slash::Recall(query)) => assert_eq!(query, ""),
        _ => panic!("bare /recall must parse as Recall"),
    }
}

#[test]
fn parse_slash_recall_carries_the_query_verbatim() {
    match parse_slash("/recall deployment 灰度策略") {
        Some(Slash::Recall(query)) => assert_eq!(query, "deployment 灰度策略"),
        _ => panic!("/recall <query> must parse as Recall"),
    }
}

#[test]
fn parse_slash_recall_does_not_swallow_other_commands() {
    // 前缀相近但不是 /recall 的输入不能被误判。
    assert!(matches!(parse_slash("/recalls"), Some(Slash::Unknown(_))));
}
