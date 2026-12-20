//! Cross-cutting helpers shared by `core` modules. Currently exposes
//! [`atomic_write`] and [`atomic_write_with_mode`] for persisting config-like
//! files (OAuth tokens, last-session pointer, ...) without ever leaving the
//! file half-written if the process is killed mid-write.
//!
//! Pattern mirrors `crates/config/src/credentials.rs::set_in` (temp file +
//! rename + 0600 chmod) — pulling it into one place avoids drift between
//! auth/session-store/quota-log writers and gives the existing call sites a
//! single, well-tested primitive.

mod atomic;
pub mod base64;
mod env;
mod image;
pub mod paths;
mod redact;

pub use atomic::{atomic_write, atomic_write_with_mode};
pub use base64::base64_encode;
pub use env::{is_safe_env_var_name, safe_env_subset, SAFE_ENV_KEYS};
pub use image::{read_image_base64, ImageAttachmentData};
pub use paths::{
    dtcloud_data_dir, dtcloud_data_dir_or_temp, filesystem_root_scope_rejection, home_dir,
    normalize_display_path, resolve_in_root,
};
pub use redact::redact_secrets;

/// Test-only: serialize tests that must mutate the process-global cwd via
/// `std::env::set_current_dir`. The cwd is shared by every thread in the
/// process, so two chdir-ing tests running in parallel silently redirect
/// each other's relative-path file operations — a classic flaky-test
/// pattern. Tests that merely *read* the cwd should not take this lock;
/// give them path-injected helper variants instead (see
/// `project_instructions::load_workspace_instructions_from`).
#[cfg(test)]
pub(crate) fn cwd_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests;
