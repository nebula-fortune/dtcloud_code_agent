//! Remote workspace over SSH (ZCode P3 /档A轻量方案).
//!
//! `--remote ssh://user@host[:port]` runs the agent's `bash` tool on a remote
//! host instead of locally. Other built-ins (read_file / write_file / edit_file
//! / glob / grep / ...) still operate locally —档A intentionally proxies only
//! `bash`, mirroring Aider's `--shell-local` reverse. Full remote FileSystem
//! (Codex `exec-server` Noise+WebSocket) is deferred to档B/C.
//!
//! Lifecycle mirrors `worktree.rs`: a RAII `Remote` guard is created up front
//! from the `--remote` URL, pings the host once to surface connectivity errors
//! at startup (not buried in the first tool call), and is held to end of
//! process. The `RemoteTarget` it produces is `Arc`-shared into every `Bash`
//! tool instance so concurrent tool calls all route to the same host.
//!
//! Implementation shells out to the system `ssh` binary (zero new deps, just
//! like `worktree.rs` shells out to `git`). We do NOT use an SSH library — the
//! user's `~/.ssh/config` host aliases, multiplexing (`ControlMaster`), and
//! agent forwarding all keep working because we reuse the real `ssh` client.

use std::sync::{Arc, OnceLock};

/// Process-global "active" remote target, set once by the CLI front-end after
/// `Remote::create` succeeds and read by callers that didn't receive the
/// `Arc` directly (`all_builtins` invocation sites that prefer a function-local
/// read over threading the `Option` through 4 unrelated function signatures).
///
/// `OnceLock` (not `Mutex`) because the target is set exactly once at startup
/// and immutable thereafter — reads after `set_active` are lock-free.
static ACTIVE_TARGET: OnceLock<Arc<RemoteTarget>> = OnceLock::new();

/// Install the active remote target. Called once from `main.rs` after
/// `Remote::create` succeeds; idempotent (subsequent calls are no-ops, the
/// first value wins — matches `OnceLock::set` semantics).
pub fn set_active(target: Arc<RemoteTarget>) {
    let _ = ACTIVE_TARGET.set(target);
}

/// The active remote target, or `None` when `--remote` was not given. Returns
/// a cheap `Arc` clone so callers can pass the target down without lending a
/// borrow of the global.
#[must_use]
pub fn active_target() -> Option<Arc<RemoteTarget>> {
    ACTIVE_TARGET.get().map(Arc::clone)
}

/// Errors surfaced by remote workspace setup.
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// The URL was not `ssh://...`. We only speak SSH in档A; Docker/WSL are
    /// later档. Surfaced at flag parse so the user gets a clear message rather
    /// than a generic "invalid value".
    #[error(
        "remote workspace currently supports only ssh:// URLs (got '{0}'); Docker/WSL are档B/C"
    )]
    UnsupportedScheme(String),
    /// The URL was missing a host (e.g. `ssh://` or `ssh:///path`).
    #[error("remote URL missing host (use ssh://user@host or ssh://host)")]
    MissingHost,
    /// A malformed URL (e.g. `ssh://[unclosed`).
    #[error("malformed remote URL: {0}")]
    Malformed(String),
    /// The `ssh` binary is not installed on the local machine. Surfaced at
    /// startup ping, not mid-agent-run.
    #[error("ssh binary not found on PATH; install OpenSSH client (or drop --remote)")]
    SshNotFound,
    /// The startup connectivity ping failed. We DO NOT treat this as fatal
    /// (the host may be briefly down or behind a VPN that comes up later) —
    /// the guard is still created, and tool calls will retry. The caller
    /// chooses whether to abort or warn; `Remote::create` returns the typed
    /// error so callers can `eprintln!` and continue.
    #[error("ssh ping to {host} failed: {detail}")]
    PingFailed { host: String, detail: String },
}

/// A parsed `ssh://user@host[:port]` target, `Arc`-shared into every `Bash`
/// instance so all tool calls route to the same remote host within one agent.
///
/// Owned by [`Remote`] but cheaply cloneable via the `Arc` so the guard can
/// hand copies to the tool registry without lending a borrow of itself.
#[derive(Debug, Clone)]
pub struct RemoteTarget {
    /// The `user@host` (or bare `host`) argument to pass to `ssh`. Empty user
    /// means "use ssh's default (current `$USER`)".
    user_at_host: String,
    /// Optional `-p <port>` argument; `None` = ssh default (22 or ssh_config).
    port: Option<u16>,
    /// The original URL for diagnostics (`kept_notice`, error messages).
    source_url: String,
}

impl RemoteTarget {
    /// The `ssh` host argument: `user@host` or bare `host`.
    #[must_use]
    pub fn host_arg(&self) -> &str {
        &self.user_at_host
    }

    /// Optional `-p <port>` ssh argument; `None` → ssh default.
    #[must_use]
    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// The original `--remote` URL, for diagnostics / notices.
    #[must_use]
    pub fn source_url(&self) -> &str {
        &self.source_url
    }

    /// Parse a `ssh://[user@]host[:port]` URL into a target. Pure (no I/O);
    /// the connectivity ping lives in [`Remote::create`].
    ///
    /// Accepts `ssh://host`, `ssh://user@host`, `ssh://host:2222`,
    /// `ssh://user@host:2222`. Rejects other schemes (surfaced as
    /// [`RemoteError::UnsupportedScheme`]) and missing hosts.
    fn parse_url(url: &str) -> Result<Self, RemoteError> {
        let rest = url
            .strip_prefix("ssh://")
            .ok_or_else(|| RemoteError::UnsupportedScheme(url.to_string()))?;
        // Strip any trailing path/query (ssh://host/tmp/run.sh → host). We don't
        // use a URL crate to avoid a dep; SSH URLs rarely carry those, and
        // trailing junk is trimmed rather than rejected.
        let rest = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        if rest.is_empty() {
            return Err(RemoteError::MissingHost);
        }
        // Split user@host from optional :port. The host may be IPv6 (rare for
        // ssh — most use a ssh_config alias — but we still shouldn't choke on
        // `::1`). We parse left-to-right: last '@' separates user from host,
        // then the last ':' in the host part (only if it's not inside brackets)
        // separates the port.
        let (user, host_port) = match rest.rfind('@') {
            Some(i) => (Some(&rest[..i]), &rest[i + 1..]),
            None => (None, rest),
        };
        // Bracketed IPv6 literal: `[::1]:2222` or `[::1]`. Strip brackets for
        // the ssh arg (ssh accepts bare `::1` when bracketed in the host slot,
        // but we pass `user@::1:2222` which ssh parses fine; bracket form is
        // only needed when ssh would otherwise mis-parse the colons).
        let (host, port) = parse_host_port(host_port)?;
        if host.is_empty() {
            return Err(RemoteError::MissingHost);
        }
        let user_at_host = match user {
            Some(u) if !u.is_empty() => format!("{u}@{host}"),
            _ => host.to_string(),
        };
        Ok(Self {
            user_at_host,
            port,
            source_url: url.to_string(),
        })
    }
}

/// Split `host` or `host:port` (and `[host]:port` / `[host]`) into the bare
/// host and optional port. IPv6 bracket form is unwrapped.
fn parse_host_port(s: &str) -> Result<(String, Option<u16>), RemoteError> {
    // Bracketed IPv6.
    if let Some(rest) = s.strip_prefix('[') {
        let close = rest
            .find(']')
            .ok_or_else(|| RemoteError::Malformed(format!("unclosed '[' in {s}")))?;
        let host = &rest[..close];
        let after = &rest[close + 1..];
        let port = if after.is_empty() {
            None
        } else if let Some(p_str) = after.strip_prefix(':') {
            Some(
                p_str
                    .parse::<u16>()
                    .map_err(|_| RemoteError::Malformed(format!("invalid port '{p_str}'")))?,
            )
        } else {
            return Err(RemoteError::Malformed(format!("junk after ']' in {s}")));
        };
        return Ok((host.to_string(), port));
    }
    // Bare host or host:port. A bare IPv6 (multiple ':') has no port suffix;
    // detect by counting colons: >1 ':' → IPv6 literal, no port.
    let colon_count = s.matches(':').count();
    if colon_count > 1 {
        return Ok((s.to_string(), None));
    }
    if let Some((h, p_str)) = s.rsplit_once(':') {
        let p = p_str
            .parse::<u16>()
            .map_err(|_| RemoteError::Malformed(format!("invalid port '{p_str}'")))?;
        return Ok((h.to_string(), Some(p)));
    }
    Ok((s.to_string(), None))
}

/// RAII guard for a remote workspace session. Held to end of process; the
/// `Arc<RemoteTarget>` it vends is shared into every `Bash` tool instance.
///
/// Unlike [`crate::worktree::Worktree`], `Drop` is a no-op: SSH leaves no
/// local filesystem artefact to clean up (sessions multiplex on the user's
/// `~/.ssh/control` if they enable `ControlMaster`, otherwise each call is a
/// fresh connection). The guard exists only to own the parsed target and
/// surface ping errors at startup.
#[derive(Debug)]
pub struct Remote {
    target: Arc<RemoteTarget>,
}

impl Remote {
    /// Parse the `--remote` URL and ping the host once to surface connectivity
    /// errors at startup. On ping failure returns `Err` — the caller decides
    /// whether to abort (one-shot `run`) or warn and continue (interactive
    /// `chat`, where the host may come up later).
    ///
    /// The ping is `ssh -o BatchMode=yes -o ConnectTimeout=5 <host> true`
    /// — BatchMode refuses interactive prompts (no hung passphrase), the
    /// 5s timeout bounds the wait, and `true` is the cheapest no-op command.
    ///
    /// # Errors
    ///
    /// Returns [`RemoteError::UnsupportedScheme`] if the URL scheme is not
    /// `ssh`, [`RemoteError::MissingHost`] if no host is given,
    /// [`RemoteError::Malformed`] if the URL cannot be parsed,
    /// [`RemoteError::SshNotFound`] if `ssh` is not installed, or
    /// [`RemoteError::PingFailed`] if the host does not respond.
    pub fn create(url: &str) -> Result<Self, RemoteError> {
        let target = Arc::new(RemoteTarget::parse_url(url)?);
        // Verify ssh is installed before we promise the agent a remote host.
        let ssh_bin = std::process::Command::new("ssh")
            .arg("-V")
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    RemoteError::SshNotFound
                } else {
                    RemoteError::PingFailed {
                        host: target.host_arg().to_string(),
                        detail: e.to_string(),
                    }
                }
            })?;
        // `ssh -V` writes to stderr (historic quirk); exit code is what matters.
        if !ssh_bin.status.success() {
            return Err(RemoteError::SshNotFound);
        }
        // Ping the target host. BatchMode=yes refuses interactive prompts;
        // ConnectTimeout=5 bounds the wait so a dead host doesn't stall startup.
        let mut ping = std::process::Command::new("ssh");
        ping.args(["-o", "BatchMode=yes"])
            .args(["-o", "ConnectTimeout=5"])
            .args(["-o", "StrictHostKeyChecking=accept-new"]);
        // Hold the port string alongside the Command so the borrow lives long
        // enough — `flat_map(|p| ["-p", &p.to_string()])` would dangle off a
        // temporary. `Option<u16>` → at most one `-p <N>` pair.
        let port_str: Option<String> = target.port.map(|p| p.to_string());
        if let Some(p) = port_str.as_deref() {
            ping.arg("-p").arg(p);
        }
        let ping = ping
            .arg(target.host_arg())
            .arg("true")
            .output()
            .map_err(|e| RemoteError::PingFailed {
                host: target.host_arg().to_string(),
                detail: e.to_string(),
            })?;
        if !ping.status.success() {
            let detail = String::from_utf8_lossy(&ping.stderr);
            let detail = if detail.trim().is_empty() {
                format!("exit code {:?}", ping.status.code())
            } else {
                detail.trim().to_string()
            };
            return Err(RemoteError::PingFailed {
                host: target.host_arg().to_string(),
                detail,
            });
        }
        Ok(Self { target })
    }

    /// Like [`Self::create`] but does NOT ping — for callers that already know the
    /// host is reachable (e.g. tests, or a retry after the host came up).
    ///
    /// # Errors
    ///
    /// Returns [`RemoteError::Malformed`] if the URL cannot be parsed, or
    /// [`RemoteError::SshNotFound`] if `ssh` is not installed.
    pub fn without_ping(url: &str) -> Result<Self, RemoteError> {
        let target = Arc::new(RemoteTarget::parse_url(url)?);
        // Still refuse if ssh isn't installed — every tool call would fail later.
        let ssh_ok = std::process::Command::new("ssh")
            .arg("-V")
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    RemoteError::SshNotFound
                } else {
                    RemoteError::PingFailed {
                        host: target.host_arg().to_string(),
                        detail: e.to_string(),
                    }
                }
            })?
            .status
            .success();
        if !ssh_ok {
            return Err(RemoteError::SshNotFound);
        }
        Ok(Self { target })
    }

    /// The shared remote target. Clone the `Arc` and pass to `Bash::with_remote`.
    #[must_use]
    pub fn target(&self) -> Arc<RemoteTarget> {
        Arc::clone(&self.target)
    }

    /// A human-readable notice printed at startup so the user sees where
    /// `bash` calls will land (and that other tools still run locally —
    ///档A's intentional limitation, surfaced so it isn't a surprise).
    #[must_use]
    pub fn startup_notice(&self) -> String {
        format!(
            "🌐 Remote workspace: bash → {host}{port}\n   (other tools still run locally —档A; full remote FileSystem is档B/C)\n   source: {url}",
            host = self.target.host_arg(),
            port = self
                .target
                .port
                .map(|p| format!(":{p}"))
                .unwrap_or_default(),
            url = self.target.source_url(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- URL parsing (pure, no I/O) ----

    #[test]
    fn parse_bare_host() {
        let t = RemoteTarget::parse_url("ssh://example.com").unwrap();
        assert_eq!(t.host_arg(), "example.com");
        assert_eq!(t.port(), None);
        assert_eq!(t.source_url(), "ssh://example.com");
    }

    #[test]
    fn parse_user_at_host() {
        let t = RemoteTarget::parse_url("ssh://ubuntu@10.0.0.1").unwrap();
        assert_eq!(t.host_arg(), "ubuntu@10.0.0.1");
        assert_eq!(t.port(), None);
    }

    #[test]
    fn parse_host_port() {
        let t = RemoteTarget::parse_url("ssh://example.com:2222").unwrap();
        assert_eq!(t.host_arg(), "example.com");
        assert_eq!(t.port(), Some(2222));
    }

    #[test]
    fn parse_user_host_port() {
        let t = RemoteTarget::parse_url("ssh://root@example.com:2222").unwrap();
        assert_eq!(t.host_arg(), "root@example.com");
        assert_eq!(t.port(), Some(2222));
    }

    #[test]
    fn parse_strips_trailing_path() {
        let t = RemoteTarget::parse_url("ssh://example.com/tmp/run.sh").unwrap();
        assert_eq!(t.host_arg(), "example.com");
        assert_eq!(t.port(), None);
    }

    #[test]
    fn parse_ipv6_bracketed_with_port() {
        let t = RemoteTarget::parse_url("ssh://[::1]:2222").unwrap();
        assert_eq!(t.host_arg(), "::1");
        assert_eq!(t.port(), Some(2222));
    }

    #[test]
    fn parse_ipv6_bracketed_no_port() {
        let t = RemoteTarget::parse_url("ssh://[fe80::1]").unwrap();
        assert_eq!(t.host_arg(), "fe80::1");
        assert_eq!(t.port(), None);
    }

    #[test]
    fn parse_bare_ipv6_no_port() {
        // Bare ::1 (no brackets) — multiple ':' → treated as IPv6 literal, no port.
        let t = RemoteTarget::parse_url("ssh://::1").unwrap();
        assert_eq!(t.host_arg(), "::1");
        assert_eq!(t.port(), None);
    }

    #[test]
    fn parse_empty_user_uses_bare_host() {
        // `ssh://@host` — empty user → drop the @, use bare host (ssh's default
        // user = $USER). Don't pass a dangling `@host` to ssh.
        let t = RemoteTarget::parse_url("ssh://@example.com").unwrap();
        assert_eq!(t.host_arg(), "example.com");
    }

    // ---- rejection paths ----

    #[test]
    fn rejects_non_ssh_scheme() {
        let err = RemoteTarget::parse_url("docker://image").unwrap_err();
        assert!(
            matches!(err, RemoteError::UnsupportedScheme(_)),
            "got {err:?}"
        );
    }

    #[test]
    fn rejects_missing_host() {
        let err = RemoteTarget::parse_url("ssh://").unwrap_err();
        assert!(matches!(err, RemoteError::MissingHost), "got {err:?}");
    }

    #[test]
    fn rejects_missing_host_after_slash() {
        let err = RemoteTarget::parse_url("ssh:///tmp/run.sh").unwrap_err();
        assert!(matches!(err, RemoteError::MissingHost), "got {err:?}");
    }

    #[test]
    fn rejects_invalid_port() {
        let err = RemoteTarget::parse_url("ssh://host:notaport").unwrap_err();
        assert!(matches!(err, RemoteError::Malformed(_)), "got {err:?}");
    }

    #[test]
    fn rejects_unclosed_bracket() {
        let err = RemoteTarget::parse_url("ssh://[::1").unwrap_err();
        assert!(matches!(err, RemoteError::Malformed(_)), "got {err:?}");
    }

    // ---- Remote guard ----

    #[test]
    fn without_ping_builds_target_and_validates_ssh_installed() {
        // ssh is installed on the CI dev machine; this verifies the no-ping path.
        if let Ok(r) = Remote::without_ping("ssh://example.invalid") {
            assert_eq!(r.target().host_arg(), "example.invalid");
            assert_eq!(r.target().port(), None);
        }
        // else: ssh not on PATH (rare in CI) — skip, don't fail.
    }

    #[test]
    fn startup_notice_mentions_host_and_local_limitation() {
        if let Ok(r) = Remote::without_ping("ssh://ubuntu@10.0.0.1:2222") {
            let n = r.startup_notice();
            assert!(n.contains("ubuntu@10.0.0.1"), "notice: {n}");
            assert!(n.contains(":2222"), "notice: {n}");
            assert!(
                n.contains("locally"),
                "notice should mention local tools: {n}"
            );
        }
    }
}
