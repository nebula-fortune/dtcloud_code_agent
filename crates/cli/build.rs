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
    // Windows：嵌入 RT_ICON 资源，否则 Explorer 显示默认空白图标。
    // 图标源文件位于仓库根的 assets/dtcode.ico（多分辨率，从 Tauri icon.ico 复制）。
    //
    // 重要：`#[cfg(windows)]` 在 build.rs 里评估的是 HOST（构建机），不是 TARGET。
    // 交叉编译时（Linux host → windows target）必须用 `CARGO_CFG_TARGET_OS`
    // 运行时判断当前构建目标是否是 Windows。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }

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

/// Embed `assets/dtcode.ico` into the Windows .exe as the RT_ICON resource.
///
/// 跳过 winres crate，直接用 `x86_64-w64-mingw32-windres` 把 .ico 编成 COFF
/// `.res` 对象文件，再用 `cargo:rustc-link-arg=...` 把它链进 .exe。
/// 优点：调用链完全可控（绕过 winres 自己的工具探测），失败信息明确。
///
/// 注意：函数本体不带 `#[cfg(windows)]`，因为 build.rs 编译在 HOST 上；
/// 交叉编译到 windows 时本函数也会编译但通过 `CARGO_CFG_TARGET_OS` 守护
/// 只在目标为 windows 时实际调用。
fn embed_windows_icon() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let icon_path = Path::new(&manifest_dir)
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("assets").join("dtcode.ico"))
        .unwrap_or_else(|| Path::new("../../assets/dtcode.ico").to_path_buf());

    if !icon_path.exists() {
        println!(
            "cargo:warning=Windows icon not found at {} — skipping icon embed",
            icon_path.display()
        );
        return;
    }

    // 探测 windres：Debian/Ubuntu mingw-w64 包装成 target-prefixed 名字，
    // 其他发行版 / 自编译可能用裸名 `windres`。
    let windres = ["x86_64-w64-mingw32-windres", "windres"]
        .into_iter()
        .find(|n| which(n).is_some())
        .unwrap_or("x86_64-w64-mingw32-windres");

    let out_dir = std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into());
    let res_file = Path::new(&out_dir).join("dtcode_icon.res");
    let rc_file = Path::new(&out_dir).join("dtcode_icon.rc");

    // windres 不能直接吃 .ico —— `.ico` 是图标容器格式，`.RES` 是 Windows
    // 资源编译器输出格式，两者不同。正确做法：先写一个 .rc 脚本把 .ico 声明
    // 成 RT_ICON 资源，再让 windres 把 .rc 编成 COFF .res。
    let rc_body = format!("IDI_ICON1 ICON \"{}\"\n", icon_path.display());
    if let Err(e) = std::fs::write(&rc_file, rc_body) {
        println!(
            "cargo:warning=failed to write {rc_file:?} ({e}); icon not embedded"
        );
        return;
    }

    let status = Command::new(windres)
        .arg("--input")
        .arg(&rc_file)
        .arg("--output")
        .arg(&res_file)
        .arg("--output-format=coff")
        .status();

    match status {
        Ok(s) if s.success() => {
            // 把生成的 COFF .res 当成普通对象文件链进最终 PE 镜像
            println!("cargo:rustc-link-arg={}", res_file.display());
            println!(
                "cargo:warning=embedded Windows icon from {} via {}",
                icon_path.display(),
                windres
            );
        }
        Ok(s) => {
            println!(
                "cargo:warning=windres exited with {s:?}; icon not embedded"
            );
        }
        Err(e) => {
            println!(
                "cargo:warning=failed to invoke {windres} ({e}); icon not embedded. \
                 Install mingw-w64: apt install mingw-w64-tools"
            );
        }
    }
}

/// `which` 的最小实现：在 PATH 中找可执行文件。Rust 1.79+ 没有 `which` crate
/// 但 std 没有这函数；这里手写一个足够用于 build script。
fn which(cmd: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").ok()?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(cmd);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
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
