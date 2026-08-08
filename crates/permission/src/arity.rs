//! Bash command arity normalization.
//!
//! Ported from OpenCode `permission/arity.ts`. A command-prefix arity table
//! identifies the "human-understandable command" from a raw shell command line,
//! so that permission rules like `Bash(npm run dev:*)` actually match
//! `npm run dev --force` (the flag `--force` would otherwise make the rule
//! miss). The principle is:
//!
//! 1. Split the command into whitespace tokens.
//! 2. Find the **longest prefix** of tokens whose joined form is a key in the
//!    arity table; `arity` is the number of tokens that define the command.
//! 3. **Flags never count as tokens** — strip them before looking up.
//! 4. Return the first `arity` real (non-flag) tokens, joined with spaces.
//!
//! Examples:
//! - `git checkout main`        → `git checkout`  (git has arity 2)
//! - `npm run dev --force`      → `npm run dev`   (npm run has arity 3; flag ignored)
//! - `python script.py`         → `python`        (not in table → first token fallback)
//! - `cargo build --release`    → `cargo build`   (cargo has arity 2)

use std::sync::LazyLock;
use std::collections::HashMap;

/// The arity table. Maps a command-prefix string to the number of **real
/// tokens** that define the command (flags excluded).
///
/// Only include a longer prefix when its arity differs from what the shorter
/// prefix already implies (e.g. `git` is 2, so `git checkout` is omitted —
/// `git checkout main` already reduces to `git checkout`).
///
/// Sourced from OpenCode's `permission/arity.ts` (~140 entries), with a few
/// additions common in Rust/JS projects.
static ARITY: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    // ---- arity 1 ----
    for k in [
        "cat", "cd", "chmod", "chown", "cp", "echo", "env", "export", "grep", "kill", "killall",
        "ln", "ls", "mkdir", "mv", "ps", "pwd", "rm", "rmdir", "sleep", "source", "tail", "touch",
        "unset", "which",
    ] {
        m.insert(k, 1usize);
    }
    // ---- arity 2 ----
    for k in [
        "bazel",
        "brew",
        "bun",
        "cargo",
        "cdk",
        "cf",
        "cmake",
        "composer",
        "consul",
        "crictl",
        "deno",
        "docker",
        "eksctl",
        "firebase",
        "flyctl",
        "git",
        "go",
        "gradle",
        "helm",
        "heroku",
        "hugo",
        "ip",
        "kind",
        "kubectl",
        "kustomize",
        "make",
        "mc",
        "minikube",
        "mongosh",
        "mysql",
        "mvn",
        "ng",
        "npm",
        "nvm",
        "nx",
        "openssl",
        "pip",
        "pipenv",
        "pnpm",
        "poetry",
        "podman",
        "psql",
        "pulumi",
        "pyenv",
        "rake",
        "rbenv",
        "redis-cli",
        "rustup",
        "serverless",
        "skaffold",
        "sls",
        "sst",
        "swift",
        "systemctl",
        "terraform",
        "tmux",
        "turbo",
        "ufw",
        "vault",
        "vercel",
        "volta",
        "wp",
        "yarn",
    ] {
        m.insert(k, 2usize);
    }
    // ---- arity 3 ----
    for k in ["aws", "az", "doctl", "gcloud", "gh", "sfdx"] {
        m.insert(k, 3usize);
    }
    // ---- longer prefixes with arity 3 ----
    for k in [
        "bun run",
        "bun x",
        "cargo add",
        "cargo run",
        "consul kv",
        "deno task",
        "docker builder",
        "docker compose",
        "docker container",
        "docker image",
        "docker network",
        "docker volume",
        "eksctl create",
        "git config",
        "git remote",
        "git stash",
        "ip addr",
        "ip link",
        "ip netns",
        "ip route",
        "kind create",
        "kubectl kustomize",
        "kubectl rollout",
        "mc admin",
        "npm exec",
        "npm init",
        "npm run",
        "npm view",
        "openssl req",
        "openssl x509",
        "pnpm dlx",
        "pnpm exec",
        "pnpm run",
        "podman container",
        "podman image",
        "pulumi stack",
        "terraform workspace",
        "vault auth",
        "vault kv",
        "yarn dlx",
        "yarn run",
    ] {
        m.insert(k, 3usize);
    }
    m
});

/// Decide whether a single token is a flag (starts with `-` and is not just
/// `-` for stdin). Flags are skipped when computing the arity prefix.
fn is_flag(tok: &str) -> bool {
    tok.len() >= 2 && tok.starts_with('-')
}

/// Normalize a raw bash command line into its canonical "command prefix" form
/// using the arity table. Returns the joined prefix (without flags).
///
/// Returns the trimmed original command if no arity entry matches.
///
/// # Examples
/// ```
/// # use dtcloud_code_permission::arity::normalize_bash_command;
/// assert_eq!(normalize_bash_command("git checkout main"), "git checkout");
/// assert_eq!(normalize_bash_command("npm run dev --force"), "npm run dev");
/// assert_eq!(normalize_bash_command("ls -la"), "ls");
/// assert_eq!(normalize_bash_command("python script.py"), "python");
/// ```
#[must_use]
pub fn normalize_bash_command(command: &str) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // Split on whitespace, drop flags, keep real tokens in order.
    let tokens: Vec<&str> = trimmed.split_whitespace().filter(|t| !is_flag(t)).collect();
    if tokens.is_empty() {
        return String::new();
    }

    // Longest-prefix lookup: try the full token list first, then shorter.
    for len in (1..=tokens.len()).rev() {
        let prefix = tokens[..len].join(" ");
        if let Some(&arity) = ARITY.get(prefix.as_str()) {
            return tokens
                .iter()
                .take(arity)
                .copied()
                .collect::<Vec<&str>>()
                .join(" ");
        }
    }

    // Default: keep the first real token (matches OpenCode's `tokens.slice(0, 1)`
    // fallback), so a rule like `Bash(python:*)` still gets a stable key.
    tokens[0].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_two_token_arity() {
        assert_eq!(normalize_bash_command("git checkout main"), "git checkout");
        assert_eq!(normalize_bash_command("git commit -m msg"), "git commit");
    }

    #[test]
    fn npm_run_three_token_arity() {
        assert_eq!(normalize_bash_command("npm run dev"), "npm run dev");
        assert_eq!(normalize_bash_command("npm run dev --force"), "npm run dev");
    }

    #[test]
    fn npm_two_token_arity() {
        assert_eq!(normalize_bash_command("npm install"), "npm install");
        assert_eq!(
            normalize_bash_command("npm install --save-dev react"),
            "npm install"
        );
    }

    #[test]
    fn cargo_two_token_arity() {
        assert_eq!(normalize_bash_command("cargo build"), "cargo build");
        assert_eq!(
            normalize_bash_command("cargo build --release"),
            "cargo build"
        );
    }

    #[test]
    fn cargo_run_three_token_arity() {
        // `cargo run` is arity 3, beats bare `cargo` arity 2 (longest prefix wins).
        assert_eq!(normalize_bash_command("cargo run main"), "cargo run main");
    }

    #[test]
    fn flags_dont_count_as_tokens() {
        assert_eq!(normalize_bash_command("ls -la /tmp"), "ls");
        assert_eq!(normalize_bash_command("rm -rf foo"), "rm");
    }

    #[test]
    fn arity_3_default() {
        assert_eq!(normalize_bash_command("gh pr list"), "gh pr list");
        assert_eq!(normalize_bash_command("aws s3 ls"), "aws s3 ls");
    }

    #[test]
    fn unknown_command_falls_back_to_first_token() {
        assert_eq!(normalize_bash_command("python script.py arg1"), "python");
        assert_eq!(
            normalize_bash_command("mycustomcmd --flag x"),
            "mycustomcmd"
        );
    }

    #[test]
    fn empty_and_whitespace() {
        assert_eq!(normalize_bash_command(""), "");
        assert_eq!(normalize_bash_command("   "), "");
    }

    #[test]
    fn only_flags_returns_empty() {
        assert_eq!(normalize_bash_command("--help"), "");
    }

    #[test]
    fn docker_compose_three_token_arity() {
        assert_eq!(
            normalize_bash_command("docker compose up -d"),
            "docker compose up"
        );
    }

    #[test]
    fn longest_prefix_beats_shorter() {
        // `npm` arity 2 vs `npm run` arity 3 → longer wins.
        assert_eq!(normalize_bash_command("npm run dev"), "npm run dev");
        // `npm install` is arity 2 (npm=2), no `npm install` entry → falls to npm.
        assert_eq!(normalize_bash_command("npm install --foo"), "npm install");
    }

    #[test]
    fn kubectl_rollout_three_arity() {
        assert_eq!(
            normalize_bash_command("kubectl rollout restart deploy/api"),
            "kubectl rollout restart"
        );
    }
}
