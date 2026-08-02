//! Integration tests for the secrets crate.

use dtcloud_code_secrets::{delete_secret, get_secret, set_secret};
use std::sync::Mutex;

// Serialize tests that modify environment variables
static ENV_MUTEX: Mutex<()> = Mutex::new(());

#[test]
fn integration_get_secret_from_direct_value() {
    let _lock = ENV_MUTEX.lock().unwrap();
    let result = get_secret(
        "my-direct-key",
        "NONEXISTENT_ENV",
        "test-service",
        "test-account",
    );
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "my-direct-key");
}

#[test]
fn integration_get_secret_from_env_var() {
    let _lock = ENV_MUTEX.lock().unwrap();
    std::env::set_var("TEST_SECRET_ENV", "env-key-value");
    let result = get_secret("", "TEST_SECRET_ENV", "test-service", "test-account");
    std::env::remove_var("TEST_SECRET_ENV");
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "env-key-value");
}

#[test]
fn integration_get_secret_empty_all_fails() {
    let _lock = ENV_MUTEX.lock().unwrap();
    // Ensure env var is not set
    std::env::remove_var("DTCLOUD_CODE_NOT_SET");
    let result = get_secret(
        "",
        "DTCLOUD_CODE_NOT_SET",
        "no-such-service",
        "no-such-account",
    );
    // Should fail because keyring won't have this entry and env is empty
    assert!(result.is_err());
}

#[test]
fn integration_set_and_delete_secret() {
    // set_secret/delete_secret use the keyring — this may fail in CI without keyring
    // So we only test that the functions don't panic in normal usage
    let result = set_secret("dtcloud-test", "integration", "test-password");
    // In CI without keyring, this may error — that's OK
    if result.is_ok() {
        let _ = delete_secret("dtcloud-test", "integration");
    }
}
