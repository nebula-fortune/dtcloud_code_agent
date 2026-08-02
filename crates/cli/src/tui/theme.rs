//! TUI color theme — unified with DTCloud design tokens.
//!
//! Provides two complete palettes (dark/light) with RGB-based colors matching
//! the web/desktop design tokens. Theme switching via Ctrl+T remaps all colors,
//! not just the background.

use ratatui::style::Color;
use std::sync::atomic::{AtomicU8, Ordering};

/// A complete color palette for a single theme mode.
#[allow(dead_code)]
pub struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub surface2: Color,
    pub border: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_muted: Color,
    pub brand: Color,
    pub green: Color,
    pub yellow: Color,
    pub red: Color,
    pub blue: Color,
    pub cyan: Color,
    pub magenta: Color,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

/// Dark palette — OLED-optimized deep blue-black.
static DARK: Palette = Palette {
    bg: rgb(12, 12, 23),
    surface: rgb(19, 19, 43),
    surface2: rgb(26, 26, 62),
    border: rgb(42, 42, 85),
    text: rgb(228, 226, 244),
    text_dim: rgb(160, 156, 200),
    text_muted: rgb(112, 104, 160),
    brand: rgb(141, 99, 224),
    green: rgb(16, 185, 129),
    yellow: rgb(245, 158, 11),
    red: rgb(239, 68, 68),
    blue: rgb(59, 130, 246),
    cyan: rgb(6, 182, 212),
    magenta: rgb(168, 85, 247),
};

/// Light palette — clean lavender-white.
static LIGHT: Palette = Palette {
    bg: rgb(248, 247, 252),
    surface: rgb(255, 255, 255),
    surface2: rgb(240, 238, 248),
    border: rgb(216, 210, 234),
    text: rgb(26, 22, 56),
    text_dim: rgb(74, 68, 128),
    text_muted: rgb(160, 156, 200),
    brand: rgb(113, 99, 224),
    green: rgb(5, 150, 105),
    yellow: rgb(217, 119, 6),
    red: rgb(220, 38, 38),
    blue: rgb(37, 99, 235),
    cyan: rgb(8, 145, 178),
    magenta: rgb(147, 51, 234),
};

static ACTIVE_PALETTE: AtomicU8 = AtomicU8::new(0); // 0=dark, 1=light

/// Get the currently active palette.
pub fn active() -> &'static Palette {
    if ACTIVE_PALETTE.load(Ordering::Relaxed) == 0 {
        &DARK
    } else {
        &LIGHT
    }
}

/// Switch to the given theme.
#[allow(dead_code)]
pub fn set_theme(dark: bool) {
    ACTIVE_PALETTE.store(if dark { 0 } else { 1 }, Ordering::Relaxed);
}

/// Whether dark theme is currently active.
#[allow(dead_code)]
pub fn is_dark() -> bool {
    ACTIVE_PALETTE.load(Ordering::Relaxed) == 0
}

// ── Semantic accessors ──
// Backward-compatible aliases (used by the current render path)
#[allow(dead_code)]
pub fn bg() -> Color {
    active().bg
}
#[allow(dead_code)]
pub fn surface() -> Color {
    active().surface
}
#[allow(dead_code)]
pub fn surface2() -> Color {
    active().surface2
}
#[allow(dead_code)]
pub fn border() -> Color {
    active().border
}
pub fn brand() -> Color {
    active().brand
}
pub fn role_user() -> Color {
    active().green
}
pub fn role_assistant() -> Color {
    active().cyan
}
pub fn warn_fg() -> Color {
    active().yellow
}
pub fn err_fg() -> Color {
    active().red
}
pub fn dim() -> Color {
    active().text_dim
}
pub fn accent() -> Color {
    active().yellow
}
pub fn sidebar_fg() -> Color {
    active().text_dim
}
pub fn sys_accent() -> Color {
    active().blue
}
#[allow(dead_code)]
pub fn text() -> Color {
    active().text
}
#[allow(dead_code)]
pub fn text_muted() -> Color {
    active().text_muted
}
