//! TUI color theme: shared semantic palette.
//!
//! Centralized so the main render path (`ui.rs`) and the extracted overlay
//! panels (`widgets.rs`) reference the same colors. Constants rather than a
//! `Theme` struct because every site that uses them is a one-shot const ref
//! — wrapping them in a struct would only add a layer of indirection with
//! no behavior change. The `Theme` type in `state.rs` is reserved for
//! user-switchable themes (a future feature); this module is the
//! always-on default.

use ratatui::style::Color;

/// Brand color — used for borders, titles, and the primary focus indicator
/// (matches the webui "primary" token).
pub const BRAND: Color = Color::Magenta;

/// User role — the speaker of a human message.
pub const ROLE_USER: Color = Color::Green;

/// Assistant role — the model output. Cyan distinguishes from user green
/// without sharing the warning palette.
pub const ROLE_ASSISTANT: Color = Color::Cyan;

/// Warning / caution foreground.
pub const WARN_FG: Color = Color::Yellow;

/// Error foreground — tool failures, deny decisions, blocked attempts.
pub const ERR_FG: Color = Color::Red;

/// Muted / dim — used for secondary text, time stamps, dividers.
pub const DIM: Color = Color::DarkGray;

/// Accent — used to highlight argument hints and inline emphasis.
pub const ACCENT: Color = Color::Yellow;

/// Sidebar foreground — slightly brighter than `DIM` so file paths stay
/// readable but don't compete with the chat content for attention.
pub const SIDEBAR_FG: Color = Color::Gray;

/// System accent — used for system messages, mode indicators.
pub const SYS_ACCENT: Color = Color::Blue;
