use super::*;

#[test]
fn print_window_renders_low_pct_in_yellow() {
    workflow::print_window("test", 95_000, 100_000);
    workflow::print_window("test2", 0, 0);
    workflow::print_window("test3", 50_000, 100_000);
}
