//! Build script for the CLI crate.
//!
//! When the `webui/` frontend directory exists at the workspace root, this
//! script runs `npm run build` to produce the SPA dist that `rust-embed`
//! packs into the binary. If the directory is absent (new clone, no frontend
//! tooling), the build proceeds silently — `rust-embed` is configured with
//! `#[allow_missing = true]` and the server falls back to the inline HTML
//! chat interface.
//!
//! To build the full webui:   `cd webui && npm install && cargo build`
//! Or just let this script do it: ensure `webui/package.json` exists and run
//! `cargo build` from the workspace root.

use std::path::Path;
use std::process::Command;

fn main() {
    // Path to the webui frontend directory (relative to workspace root).
    // build.rs runs from `crates/cli/`, so we go up two levels.
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let webui_dir = Path::new(&manifest_dir)
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("webui"))
        .unwrap_or_else(|| Path::new("../../webui").to_path_buf());

    // Only run if the webui directory and package.json exist.
    let package_json = webui_dir.join("package.json");
    if !package_json.exists() {
        // No frontend source — this is fine. The binary works with inline
        // HTML fallback; `#[allow_missing = true]` on the RustEmbed struct
        // handles this case.
        println!("cargo:warning=webui/ not found — skipping SPA build. Use inline HTML fallback.");
        return;
    }

    let dist_dir = webui_dir.join("dist");
    let dist_index = dist_dir.join("index.html");

    // Check if a build is needed: if dist/index.html is newer than all source
    // files, skip the build. This avoids re-running npm on every cargo build.
    let needs_build = needs_rebuild(&webui_dir, &dist_index);

    if !needs_build {
        println!("cargo:warning=webui/ dist is up-to-date — skipping npm build.");
        return;
    }

    // Run npm install if either the local or workspace install is missing.
    let node_modules = webui_dir.join("node_modules");
    let workspace_modules = webui_dir
        .parent()
        .map(|p| p.join("node_modules"))
        .unwrap_or_default();
    if !node_modules.exists() || !workspace_modules.exists() {
        println!("cargo:warning=webui/ running npm install...");
        let status = Command::new("npm")
            .arg("install")
            .arg("--prefix")
            .arg(&webui_dir)
            .status()
            .expect("failed to run npm install");
        if !status.success() {
            println!("cargo:warning=npm install failed — SPA build skipped. Inline HTML fallback will be used.");
            return;
        }
    }

    // Run npm run build.
    println!("cargo:warning=webui/ building SPA frontend...");
    let status = Command::new("npm")
        .arg("run")
        .arg("build")
        .arg("--prefix")
        .arg(&webui_dir)
        .status()
        .expect("failed to run npm build");

    if !status.success() {
        println!("cargo:warning=npm run build failed — SPA bundle may be stale.");
        return;
    }

    println!("cargo:warning=webui/ SPA build complete.");
}

/// Check whether the SPA dist needs to be rebuilt by comparing file
/// modification times of source files vs the dist index.html.
fn needs_rebuild(webui_dir: &Path, dist_index: &Path) -> bool {
    if !dist_index.exists() {
        return true;
    }

    let dist_mtime = std::fs::metadata(dist_index)
        .ok()
        .and_then(|m| m.modified().ok());

    let Some(dist_time) = dist_mtime else {
        return true;
    };

    // Check all tracked source files. A partial list caused stale UI bundles
    // after changing a panel that was not listed here.
    let sources = [
        "package.json",
        "vite.config.ts",
        "tsconfig.json",
        "tailwind.config.js",
        "postcss.config.js",
        "index.html",
        "src/main.tsx",
        "src/App.tsx",
        "src/styles.css",
        "src/lib/api.ts",
        "src/lib/markdown.ts",
        "src/hooks/useChat.ts",
        "src/hooks/useSession.ts",
        "src/components/chat/ChatPanel.tsx",
        "src/components/chat/InputArea.tsx",
        "src/components/chat/MessageBubble.tsx",
        "src/components/chat/SessionList.tsx",
        "src/components/common/Icons.tsx",
        "src/components/layout/TitleBar.tsx",
        "src/components/layout/ActivityBar.tsx",
        "src/components/layout/StatusBar.tsx",
        "src/components/common/ErrorBoundary.tsx",
        "src/components/layout/CommandPalette.tsx",
        "src/components/panels/SidebarPanel.tsx",
        "src/components/panels/BottomPanel.tsx",
    ];

    for src in &sources {
        let path = webui_dir.join(src);
        if let Ok(meta) = std::fs::metadata(&path) {
            if let Ok(mtime) = meta.modified() {
                if mtime > dist_time {
                    return true;
                }
            }
        }
    }

    false
}
