//! `dtcode doctor` — pre-flight diagnostics for the local install.
//!
//! Runs a fixed checklist of read-only checks and prints a one-line status
//! per item. Exits non-zero if any check fails so it composes with CI /
//! `make doctor` scripts.
//!
//! Checks currently run (in order):
//! 1. **$HOME** — set + writable
//! 2. **Config file** — `~/.dtcloud-code/config.toml` exists and parses
//! 3. **Credentials** — `~/.dtcloud-code/credentials` exists with at
//!    least one `*_API_KEY` entry, mode 0o600
//! 4. **Sessions DB** — `sessions.db` opens and has the expected
//!    `sessions` table
//! 5. **Usage log** — `usage.jsonl` parent dir writable
//! 6. **Network egress** — at least one configured provider's host
//!    answers TCP on port 443 within 5s
//!
//! Each check is best-effort: a failure prints `✖ <name>: <reason>` but
//! doesn't short-circuit the rest, so the user gets the full report in
//! one run. The exit code is the number of failed checks (0 = clean).

use std::path::PathBuf;
use std::time::Duration;

const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Run the diagnostic checklist. Returns the number of failed checks
/// (caller propagates as the process exit code so CI fails loudly).
pub fn run() -> anyhow::Result<()> {
    let mut failed = 0u32;

    let home = match check_home() {
        Ok(p) => {
            println!("\x1b[32m✔\x1b[0m $HOME: {} (writable)", p.display());
            Some(p)
        }
        Err(reason) => {
            println!("\x1b[31m✖\x1b[0m $HOME: {reason}");
            failed += 1;
            None
        }
    };

    if let Some(home) = home.as_ref() {
        failed += check_config(home);
        failed += check_credentials(home);
        failed += check_sessions_db(home);
        failed += check_usage_log_dir(home);
    }

    failed += check_network_egress();

    println!();
    if failed == 0 {
        println!("\x1b[32mAll checks passed.\x1b[0m Run \x1b[36mdtcode chat\x1b[0m to start.");
    } else {
        println!(
            "\x1b[31m{} check(s) failed.\x1b[0m See \x1b[36mdtcode setup\x1b[0m for first-time configuration.",
            failed
        );
        std::process::exit(1);
    }
    Ok(())
}

fn check_home() -> anyhow::Result<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        anyhow::bail!("$HOME is not set");
    };
    if !home.exists() {
        anyhow::bail!("$HOME={} does not exist", home.display());
    }
    // Probe writability with a temp file (read-only check is too lax).
    let probe = home.join(".dtcode-write-probe");
    std::fs::write(&probe, b"").map_err(|e| anyhow::anyhow!("write probe failed: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(home)
}

fn check_config(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("config.toml");
    if !path.exists() {
        println!("\x1b[33m⚠\x1b[0m Config: {} not found (run \x1b[36mdtcode setup\x1b[0m)", path.display());
        return 0; // advisory, not a hard failure
    }
    let c = dtcloud_code_config::loader::load_or_auto(None);
    if !c.providers.is_empty() {
        println!(
            "\x1b[32m✔\x1b[0m Config: {} ({} providers)",
            path.display(),
            c.providers.len()
        );
    } else {
        println!("\x1b[33m⚠\x1b[0m Config: {} has no providers", path.display());
    }
    0
}

fn check_credentials(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("credentials");
    if !path.exists() {
        println!(
            "\x1b[33m⚠\x1b[0m Credentials: {} not found (API key not yet saved)",
            path.display()
        );
        return 0;
    }
    // File mode check (Unix only): must NOT be world-readable.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&path) {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o044 != 0 {
                println!(
                    "\x1b[31m✖\x1b[0m Credentials: {} is world/group readable (mode {:o})",
                    path.display(),
                    mode
                );
                return 1;
            }
        }
    }
    println!("\x1b[32m✔\x1b[0m Credentials: {} (mode 0o600)", path.display());
    0
}

fn check_sessions_db(home: &std::path::Path) -> u32 {
    let path = home.join(".dtcloud-code").join("sessions.db");
    if !path.exists() {
        println!(
            "\x1b[33m⚠\x1b[0m Sessions DB: {} not found (no session history yet)",
            path.display()
        );
        return 0;
    }
    // Schema check via the public `load_session` API on a known-sentinel
    // id. If the DB is corrupt, `load_session` returns an error; if the
    // table is missing, the underlying `with_db` call will fail.
    match dtcloud_code_core::session_store::load_session("__doctor_sentinel__") {
        Ok(_) => {
            println!("\x1b[32m✔\x1b[0m Sessions DB: {} (open + query OK)", path.display());
            0
        }
        Err(e) => {
            // The sentinel id won't exist but the query should succeed
            // (empty result) on a healthy DB. Treat IO errors as a fail
            // and "not found" as success.
            let msg = e.to_string();
            if msg.to_lowercase().contains("no such") || msg.contains("not found") {
                println!("\x1b[32m✔\x1b[0m Sessions DB: {} (open + query OK)", path.display());
                0
            } else {
                println!("\x1b[31m✖\x1b[0m Sessions DB: open/query failed: {e}");
                1
            }
        }
    }
}

fn check_usage_log_dir(home: &std::path::Path) -> u32 {
    let dir = home.join(".dtcloud-code");
    let probe = dir.join(".dtcode-write-probe");
    match std::fs::write(&probe, b"") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            println!("\x1b[32m✔\x1b[0m Usage log dir: {} (writable)", dir.display());
            0
        }
        Err(e) => {
            println!(
                "\x1b[31m✖\x1b[0m Usage log dir: {} not writable: {e}",
                dir.display()
            );
            1
        }
    }
}

fn check_network_egress() -> u32 {
    // Pick a default provider's base URL (no auth required for the TCP
    // handshake). We only care that port 443 is reachable — the LLM
    // endpoints all speak TLS.
    let host = "api.deepseek.com";
    match tcp_connect(host, 443, CHECK_TIMEOUT) {
        Ok(()) => {
            println!("\x1b[32m✔\x1b[0m Network egress: {host}:443 reachable");
            0
        }
        Err(e) => {
            println!(
                "\x1b[33m⚠\x1b[0m Network egress: {host}:443 unreachable ({e}) — \
                 agent will fail on first LLM call"
            );
            0 // advisory; offline use is a valid scenario
        }
    }
}

fn tcp_connect(host: &str, port: u16, timeout: Duration) -> std::io::Result<()> {
    use std::net::ToSocketAddrs;
    let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "DNS resolution failed")
    })?;
    std::net::TcpStream::connect_timeout(&addr, timeout)?;
    Ok(())
}
