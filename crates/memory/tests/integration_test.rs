//! Integration tests for the memory crate.
//! Tests the full lifecycle: remember → recall → search → forget → purge.

use dtcloud_code_memory::Memory;
use std::sync::Once;

static SETUP: Once = Once::new();

fn setup() {
    SETUP.call_once(|| {
        // Ensure we use a temp dir for tests, not the real ~/.dtcloud-code/memory.db
        std::env::set_var("HOME", "/tmp/dtcloud-memory-test");
    });
}

#[test]
fn integration_remember_and_recall() {
    setup();
    let mem = Memory::load();
    mem.remember("test_key", "test_value");
    let result = mem.recall("test_key");
    assert_eq!(result, Some("test_value".to_string()));
    mem.forget("test_key");
}

#[test]
fn integration_forget_removes_entry() {
    setup();
    let mem = Memory::load();
    mem.remember("forget_me", "gone");
    assert!(mem.forget("forget_me"));
    assert_eq!(mem.recall("forget_me"), None);
}

#[test]
fn integration_search_finds_by_value() {
    setup();
    let mem = Memory::load();
    mem.remember("search_key", "searchable content here");
    let results = mem.search("searchable");
    assert!(!results.is_empty(), "should find by value content");
    let found = results.iter().any(|(k, _)| k == "search_key");
    assert!(found, "should contain the remembered key");
    mem.forget("search_key");
}

#[test]
fn integration_list_returns_all() {
    setup();
    let mem = Memory::load();
    mem.remember("list_a", "va");
    mem.remember("list_b", "vb");
    let all = mem.list();
    assert!(all.iter().any(|(k, _)| k == "list_a"));
    assert!(all.iter().any(|(k, _)| k == "list_b"));
    mem.forget("list_a");
    mem.forget("list_b");
}
