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
    // 指示 build.rs 重跑时机：webui 源文件或图标变化时才重新编译。
    // （放在函数体顶层，避免下面的 early return 跳过它。）
    println!("cargo:rerun-if-changed=build.rs");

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
        // Windows 上 npm 是 .cmd 批处理脚本，std::Command 不会自动按 PATHEXT
        // 解析后缀，必须经 `cmd /C` 调用，否则 NotFound 直接 panic。
        // 注意：不用 `--prefix <path>` 传路径——路径含空格/中文时与 cmd /C 的
        // 引号处理冲突，改用 current_dir 在目标目录执行，参数里完全不出现路径。
        let status = run_npm(&webui_dir, &["install"]);
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => {
                println!(
                    "cargo:warning=npm install exited with {s:?} — SPA build skipped. \
                     Inline HTML fallback will be used."
                );
                return;
            }
            Err(e) => {
                println!(
                    "cargo:warning=failed to run npm install ({e}) — SPA build skipped. \
                     Install Node.js or run `npm install` in webui/ manually. \
                     Inline HTML fallback will be used."
                );
                return;
            }
        }
    }

    // Run npm run build.
    println!("cargo:warning=webui/ building SPA frontend...");
    let status = run_npm(&webui_dir, &["run", "build"]);
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            println!("cargo:warning=npm run build exited with {s:?} — SPA bundle may be stale.");
            return;
        }
        Err(e) => {
            println!(
                "cargo:warning=failed to run npm build ({e}) — SPA bundle may be stale."
            );
            return;
        }
    }

    println!("cargo:warning=webui/ SPA build complete.");
}

/// Embed `assets/dtcode.ico` into the Windows .exe as the RT_ICON resource.
///
/// 两条路径，按构建模式自动选择：
///
/// - **原生 Windows 构建**（build.rs 本身编译在 Windows 上，即 `cfg!(windows)` 为真）
///   走 `winres` crate。winres 内部会自动探测 MSVC 的 `rc.exe`（含 VS Build Tools
///   环境），不需要 windres，也不需要把 rc.exe 放进全局 PATH。这是
///   `cargo build` 在 Windows 开发机上的正常路径。
///
/// - **交叉编译**（host=Linux/macOS, target=windows）winres 不可用（它依赖
///   目标机的 rc.exe），改用 `x86_64-w64-mingw32-windres` 把 .ico 经 .rc 编成
///   COFF .res 对象文件链进 PE 镜像。这是 CI/release 构建路径。
///
/// 注意：build.rs 里的 `#[cfg(windows)]` / `cfg!(windows)` 评估的是 **HOST**
/// （运行 build.rs 的机器），不是 TARGET。所以用 `cfg!(windows)` 判断"是否
/// 原生构建"，用 `CARGO_CFG_TARGET_OS` 判断"目标是否 windows"，两者配合。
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

    // 图标源变化时重跑 build.rs。
    println!("cargo:rerun-if-changed={}", icon_path.display());

    if cfg!(windows) {
        // 原生 Windows 构建：交给 winres（自动找 rc.exe）。
        embed_icon_winres(&icon_path);
    } else {
        // 交叉编译（Linux/macOS → windows）：用 windres。
        embed_icon_windres(&icon_path);
    }
}

/// 原生 Windows 构建路径：通过 `winres` crate 调用 MSVC `rc.exe`。
fn embed_icon_winres(icon_path: &Path) {
    let mut res = winres::WindowsResource::new();
    res.set_icon_with_id(&icon_path.to_string_lossy(), "IDI_ICON1");
    if let Err(e) = res.compile() {
        println!(
            "cargo:warning=winres compile failed ({e}); icon not embedded. \
             Ensure Windows SDK / rc.exe is available (e.g. VS Build Tools)."
        );
        return;
    }
    println!(
        "cargo:warning=embedded Windows icon from {} via winres (rc.exe)",
        icon_path.display()
    );
}

/// 交叉编译路径：host=Linux/macOS，target=windows。用 MinGW windres 把
/// .ico（经 .rc 脚本）编成 COFF .res，再作为对象文件链进 PE。
fn embed_icon_windres(icon_path: &Path) {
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

/// 在 `cwd` 目录下运行 `npm <args...>`。
///
/// Windows 上 npm 是 `.cmd` 批处理脚本，`std::process::Command::new("npm")`
/// 不会按 PATHEXT 解析后缀，会直接 NotFound。标准做法是经 `cmd /C npm ...`
/// 调用，让 cmd.exe 负责后缀解析。非 Windows 直接 exec npm。
///
/// 用 `current_dir` 切换工作目录而不是 `npm --prefix <path>`：路径含空格/中文
/// 时，`--prefix` 的参数与 `cmd /C` 的引号处理会冲突（npm 收到带引号的字面
/// 路径），current_dir 则完全不把路径放进命令行，最稳。
fn run_npm(cwd: &Path, args: &[&str]) -> std::io::Result<std::process::ExitStatus> {
    if cfg!(target_os = "windows") {
        // 把参数拼成单行交给 cmd /C。这里 args 不含路径（见上），不会有空格，
        // 无需特殊引号处理。
        let mut line = String::from("npm");
        for a in args {
            line.push(' ');
            line.push_str(a);
        }
        Command::new("cmd")
            .current_dir(cwd)
            .arg("/C")
            .arg(line)
            .status()
    } else {
        Command::new("npm").current_dir(cwd).args(args).status()
    }
}

/// `which` 的最小实现：在 PATH 中找可执行文件。Rust 1.79+ 没有 `which` crate
/// 但 std 没有这函数；这里手写一个足够用于 build script。
///
/// Windows 上还会尝试 PATHEXT 后缀（`.exe`/`.cmd`/`.bat`），否则裸名匹配
/// 永远找不到 `npm.cmd` 这类脚本。
fn which(cmd: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var("PATH").ok()?;
    // Windows 可执行后缀；非 Windows 为空（只匹配裸名）。
    let exts_owned: String;
    let exts: Vec<&str> = if cfg!(windows) {
        exts_owned = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
        exts_owned.split(';').collect()
    } else {
        vec![""]
    };
    for dir in std::env::split_paths(&path) {
        for ext in &exts {
            let mut name = cmd.to_string();
            if !ext.is_empty() && !name.to_ascii_uppercase().ends_with(&ext.to_ascii_uppercase()) {
                name.push_str(ext);
            }
            let candidate = dir.join(&name);
            if candidate.is_file() {
                return Some(candidate);
            }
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
