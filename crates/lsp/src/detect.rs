//! Language detection: maps a source file (by extension) to its [`LanguageServer`]
//! specification, and walks up the directory tree to find the language's project
//! root so the LSP gets a sensible `rootUri`.
//!
//! The old `lsp_query` `detect_lsp` was a flat extension → server table with no
//! notion of project root, and it always passed `current_dir()` as the LSP root.
//! That works when you launch the agent from the repo root, but the agent often
//! runs against subdirectories, so the LSP would re-index the wrong tree. This
//! module fixes both: (1) explicit per-language project-root markers, (2) the
//! `LanguageServer` carries a human-readable `name` and install hints for
//! friendlier errors.

use dtcloud_code_core::error::{CoreError, Result};
use std::path::{Path, PathBuf};

/// All the configuration needed to spawn one language server.
#[derive(Debug, Clone)]
pub struct LanguageServer {
    /// Short human-readable id (e.g. `"rust-analyzer"`).
    pub name: &'static str,
    /// The binary name to look up on `$PATH`.
    pub command: &'static str,
    /// Fixed command-line args (most LSP servers are `--stdio` or take none).
    pub args: &'static [&'static str],
    /// Files / dirs whose presence marks the root of a project in this language.
    /// Used by [`find_project_root`] to walk up the tree. Order matters only for
    /// determinism — the first marker found at a given ancestor wins.
    pub root_markers: &'static [&'static str],
    /// One-line install hint surfaced to the user when the binary is missing.
    pub install_hint: &'static str,
}

// -----------------------------------------------------------------------
// Server table. Add a language by appending here; no other code changes.
// -----------------------------------------------------------------------

/// The canonical server for a file extension, or `None` if unsupported.
///
/// `must_use` so callers don't silently ignore an "unsupported" result.
#[must_use]
pub fn server_for_extension(ext: &str) -> Option<LanguageServer> {
    Some(match ext {
        // Rust.
        "rs" => LanguageServer {
            name: "rust-analyzer",
            command: "rust-analyzer",
            args: &[],
            root_markers: &["Cargo.toml"],
            install_hint: "rustup component add rust-analyzer",
        },
        // TypeScript / JavaScript (tsserver wrapped).
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => LanguageServer {
            name: "typescript-language-server",
            command: "typescript-language-server",
            args: &["--stdio"],
            root_markers: &["package.json", "tsconfig.json", "jsconfig.json"],
            install_hint: "npm install -g typescript-language-server typescript",
        },
        // Python (Pyright — the same server VS Code's Python extension uses).
        "py" | "pyi" => LanguageServer {
            name: "pyright-langserver",
            command: "pyright-langserver",
            args: &["--stdio"],
            root_markers: &[
                "pyproject.toml",
                "setup.py",
                "setup.cfg",
                "requirements.txt",
            ],
            install_hint: "npm install -g pyright   (or: pip install pyright)",
        },
        // Go.
        "go" => LanguageServer {
            name: "gopls",
            command: "gopls",
            args: &[],
            root_markers: &["go.mod"],
            install_hint: "go install golang.org/x/tools/gopls@latest",
        },
        // C / C++ (clangd).
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hxx" => LanguageServer {
            name: "clangd",
            command: "clangd",
            args: &[],
            root_markers: &["compile_commands.json", "CMakeLists.txt", "Makefile"],
            install_hint: "install clangd (e.g. apt install clangd, brew install llvm)",
        },
        // Java (Eclipse JDT.LS).
        "java" => LanguageServer {
            name: "jdtls",
            command: "jdtls",
            args: &[],
            root_markers: &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
            ],
            install_hint:
                "install Eclipse JDT Language Server (https://github.com/eclipse/eclipse.jdt.ls)",
        },
        // C# (OmniSharp / net6+ dotnet-tools).
        "cs" => LanguageServer {
            name: "OmniSharp",
            command: "OmniSharp",
            args: &["-lsp"],
            root_markers: &[".csproj", ".sln"],
            install_hint: "download OmniSharp (https://github.com/OmniSharp/omnisharp-roslyn)",
        },
        // Ruby (Solargraph).
        "rb" => LanguageServer {
            name: "solargraph",
            command: "solargraph",
            args: &["stdio"],
            root_markers: &["Gemfile", "Rakefile", ".ruby-version"],
            install_hint: "gem install solargraph",
        },
        _ => return None,
    })
}

/// Detect a server from a *file path* (looks at the extension).
#[must_use]
pub fn server_for_file(path: &str) -> Option<LanguageServer> {
    let ext = Path::new(path).extension()?.to_str()?;
    server_for_extension(ext)
}

/// The `languageId` LSP expects in `textDocument/didOpen` for a file.
///
/// This is almost always the bare extension, but the spec defines a few
/// multi-letter ids (`typescriptreact`, `javascriptreact`, `typescript` vs `ts`)
/// that some servers validate strictly, so we map them explicitly.
#[must_use]
pub fn language_id(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
    {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyi" => "python",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hxx" => "cpp",
        "java" => "java",
        "cs" => "csharp",
        "rb" => "ruby",
        _ => "plaintext",
    }
}

/// Walk up from `start` looking for any of `root_markers`. Returns the first
/// ancestor directory that contains one, or `None` if none is found before the
/// filesystem root. `start` itself is included in the search.
///
/// Falls back to `start` if it is not an absolute path or does not exist; the
/// caller (`LspClient::start`) then uses the cwd instead.
#[must_use]
pub fn find_project_root(start: &Path, root_markers: &[&str]) -> Option<PathBuf> {
    let abs = if start.is_absolute() {
        start.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(start)
    };

    for dir in abs.ancestors() {
        for marker in root_markers {
            if dir.join(marker).exists() {
                return Some(dir.to_path_buf());
            }
        }
    }
    None
}

/// File → `file://` URI. Absolute-izes relative paths against the cwd, then
/// percent-encodes the minimum required characters. We deliberately only
/// encode what `file://` URIs require (`#`, `?`, `%`, space) rather than
/// pulling in a `url` crate dependency — the LSP servers we target all accept
/// this encoding.
#[must_use]
pub fn file_uri(path: &str) -> String {
    let p = Path::new(path);
    let abs: PathBuf = if p.is_absolute() {
        p.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p.to_path_buf()
    };
    let s = abs.to_string_lossy();
    let mut out = String::with_capacity(s.len() + 8);
    out.push_str("file://");
    for &b in s.as_bytes() {
        match b {
            b'#' | b'?' | b'%' | b' ' => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
            // Encode anything outside printable ASCII (e.g. UTF-8 multibyte).
            0x21..=0x7E => out.push(b as char),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// Convert a `file://` URI back to a filesystem path (best-effort, for display).
#[must_use]
pub fn uri_to_path(uri: &str) -> String {
    uri.strip_prefix("file://")
        .unwrap_or(uri)
        .percent_decode_lossy()
        .into_owned()
}

// Small helper trait to avoid pulling the `percent-encoding` crate.
trait PercentDecode {
    fn percent_decode_lossy(&self) -> std::borrow::Cow<'_, str>;
}

impl PercentDecode for str {
    fn percent_decode_lossy(&self) -> std::borrow::Cow<'_, str> {
        if !self.contains('%') {
            return std::borrow::Cow::Borrowed(self);
        }
        let bytes = self.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push(h * 16 + l);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        String::from_utf8(out)
            .map(std::borrow::Cow::Owned)
            .unwrap_or_else(|_| std::borrow::Cow::Borrowed(self))
    }
}

const fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Make sure the LSP server binary is on `$PATH`. Returns the friendly
/// [`LanguageServer`] on success, or a [`CoreError`] carrying `install_hint`.
pub async fn require_on_path(server: &LanguageServer) -> Result<()> {
    // 跨平台探测：Unix `which` 在 Windows 不存在（此前导致 Windows 上所有
    // LSP server 永远报 not found——LSP-in-write 反馈环从未真正生效）。
    // 直接扫 $PATH：无子进程、无 shell 差异，还能认 .cmd/.bat 等 Windows 形态。
    if find_on_path(server.command).is_none() {
        return Err(CoreError::ToolError(format!(
            "LSP server '{}' not found on $PATH. Install it, e.g.:\n    {}",
            server.command, server.install_hint
        )));
    }
    Ok(())
}

/// 在 $PATH 上定位可执行文件。Windows 依次尝试 .exe/.cmd/.bat 后缀。
#[must_use]
pub fn find_on_path(bin: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path) {
        for ext in exts {
            let candidate = dir.join(format!("{bin}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Convenience: the protocol-level workspace folder for a given path.
/// Exposed so the client doesn't have to repeat the URI-building dance.
#[must_use]
pub fn workspace_folder(root: &Path) -> serde_json::Value {
    serde_json::json!({
        "uri": file_uri(&root.to_string_lossy()),
        "name": root.file_name().map(|n| n.to_string_lossy().into_owned())
                       .unwrap_or_else(|| "workspace".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_for_known_extensions() {
        assert_eq!(server_for_extension("rs").unwrap().name, "rust-analyzer");
        assert_eq!(
            server_for_extension("tsx").unwrap().name,
            "typescript-language-server"
        );
        assert_eq!(
            server_for_extension("py").unwrap().name,
            "pyright-langserver"
        );
        assert_eq!(server_for_extension("go").unwrap().name, "gopls");
        assert_eq!(server_for_extension("cpp").unwrap().name, "clangd");
        assert_eq!(server_for_extension("java").unwrap().name, "jdtls");
        assert_eq!(server_for_extension("cs").unwrap().name, "OmniSharp");
        assert_eq!(server_for_extension("rb").unwrap().name, "solargraph");
    }

    #[test]
    fn server_for_unknown_extension() {
        assert!(server_for_extension("md").is_none());
        assert!(server_for_extension("").is_none());
    }

    #[test]
    fn server_for_file_uses_extension() {
        assert_eq!(server_for_file("/x/y/z.go").unwrap().name, "gopls");
        assert!(server_for_file("README").is_none());
    }

    #[test]
    fn language_id_known() {
        assert_eq!(language_id("a.rs"), "rust");
        assert_eq!(language_id("a.ts"), "typescript");
        assert_eq!(language_id("a.tsx"), "typescriptreact");
        assert_eq!(language_id("a.jsx"), "javascriptreact");
        assert_eq!(language_id("a.py"), "python");
        assert_eq!(language_id("a.go"), "go");
        assert_eq!(language_id("a.cpp"), "cpp");
        assert_eq!(language_id("a.cs"), "csharp");
        assert_eq!(language_id("a.rb"), "ruby");
        assert_eq!(language_id("README"), "plaintext");
    }

    /// 平台相关的绝对路径示例：unix 用根路径，Windows 用盘符路径
    /// （根路径在 Windows 是"当前盘相对"，会产生 file://D:/... 形态）。
    fn sample_abs(suffix: &str) -> String {
        #[cfg(unix)]
        {
            format!("/a/{suffix}")
        }
        #[cfg(windows)]
        {
            format!("C:/a/{suffix}")
        }
    }

    #[test]
    fn file_uri_absolute() {
        let uri = file_uri(&sample_abs("b/c.rs"));
        #[cfg(unix)]
        assert_eq!(uri, "file:///a/b/c.rs");
        #[cfg(windows)]
        assert_eq!(uri, "file://C:/a/b/c.rs");
    }

    #[test]
    fn file_uri_encodes_space_and_special() {
        let uri = file_uri(&sample_abs("b c#.rs"));
        assert!(uri.ends_with("/a/b%20c%23.rs"), "got {uri}");
        assert!(uri.starts_with("file://"), "got {uri}");
    }

    #[test]
    fn file_uri_encodes_utf8_multibyte() {
        let uri = file_uri(&sample_abs("文件.rs"));
        // %E6%96%87 is the UTF-8 of 文 (U+6587).
        assert!(uri.contains("/%E6%96%87"), "got {uri}");
    }

    #[test]
    fn uri_to_path_roundtrip() {
        let p = sample_abs("b c.rs");
        assert_eq!(uri_to_path(&file_uri(&p)), p);
    }

    #[test]
    fn uri_to_path_no_prefix_passthrough() {
        assert_eq!(uri_to_path("git://x"), "git://x");
    }

    #[test]
    fn find_project_root_finds_marker_in_ancestor() {
        // We're running inside /opt/DeepSeek-Rust which has a Cargo.toml at the
        // workspace root. Walk up from this crate's src dir to find it.
        let start = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let root = find_project_root(&start, &["Cargo.toml"]).expect("found Cargo.toml");
        assert!(root.join("Cargo.toml").exists());
        // Should resolve to the workspace root, not the crate dir (this crate
        // has no Cargo.toml? it does — assert it's an ancestor of the start).
        assert!(start.starts_with(&root) || root == start.parent().unwrap());
    }

    #[test]
    fn find_project_root_no_marker_returns_none() {
        // /tmp almost certainly has no Cargo.toml in its ancestors up to /
        let tmp = std::env::temp_dir();
        let r = find_project_root(&tmp, &["definitely-not-a-marker-xyz123"]);
        assert!(r.is_none(), "got {r:?}");
    }

    #[test]
    fn workspace_folder_shape() {
        #[cfg(unix)]
        let (input, expected) = (Path::new("/x/myproj"), "file:///x/myproj");
        #[cfg(windows)]
        let (input, expected) = (Path::new("C:/x/myproj"), "file://C:/x/myproj");
        let v = workspace_folder(input);
        assert_eq!(v["uri"], expected);
        assert_eq!(v["name"], "myproj");
    }

    #[tokio::test]
    async fn require_on_path_for_known_binary() {
        // `which` itself is on PATH in any sane test environment; `cargo`
        // should also be present. Pick `cargo` so the assertion is stable.
        let server = LanguageServer {
            name: "cargo",
            command: "cargo",
            args: &[],
            root_markers: &[],
            install_hint: "",
        };
        // Should succeed.
        assert!(require_on_path(&server).await.is_ok());
    }

    #[tokio::test]
    async fn require_on_path_for_missing_binary() {
        let server = LanguageServer {
            name: "nope",
            command: "definitely-not-a-real-binary-xyz123",
            args: &[],
            root_markers: &[],
            install_hint: "install hint here",
        };
        let err = require_on_path(&server).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not found"), "got: {msg}");
        assert!(msg.contains("install hint here"), "got: {msg}");
    }
}
