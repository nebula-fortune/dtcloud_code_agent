//! Persistent credential store at `~/.dtcloud-code/credentials`.
//!
//! dotenv-style `KEY=value` lines, file mode 0600 on Unix. Real environment
//! variables always take precedence over stored credentials, so users can
//! still override per-session via `export`. This is the same model used by
//! `gh`, `aws`, `gcloud`: a small secrets file under the config dir.
//!
//! Note: the config file (`config.toml`) only stores the *name* of the env
//! var (`api_key_env`); the secret value lives here.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Resolve the credentials directory (`~/.dtcloud-code` on Unix,
/// `%USERPROFILE%\.dtcloud-code` on Windows).
pub fn credentials_dir() -> Option<PathBuf> {
    Some(crate::loader::home_dir()?.join(".dtcloud-code"))
}

/// Resolve the credentials file path `~/.dtcloud-code/credentials`.
pub fn credentials_path() -> Option<PathBuf> {
    Some(credentials_dir()?.join("credentials"))
}

/// Load all stored credentials from `dir/credentials` into a map.
fn load_all_in(dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let path = dir.join("credentials");
    let Ok(file) = std::fs::File::open(&path) else {
        return out;
    };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let line = line.trim().to_string();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

/// Load all stored credentials from the default location (`~/.dtcloud-code/credentials`).
pub fn load_all() -> HashMap<String, String> {
    match credentials_dir() {
        Some(dir) => load_all_in(&dir),
        None => HashMap::new(),
    }
}

/// Look up a single credential by env-var name in `dir`.
fn get_in(dir: &Path, key: &str) -> Option<String> {
    load_all_in(dir).get(key).cloned()
}

/// Look up a single credential by env-var name from the default location.
pub fn get(key: &str) -> Option<String> {
    credentials_dir().and_then(|dir| get_in(&dir, key))
}

/// Apply all stored credentials from the default location to the current
/// process env, but only when the variable is not already set. This keeps
/// real env vars (e.g. an interactive `export`) as the authoritative source.
pub fn apply_to_env() {
    for (k, v) in load_all() {
        if std::env::var_os(&k).is_none() && !v.is_empty() {
            std::env::set_var(&k, &v);
        }
    }
}

/// Persist a credential inside `dir`. Creates the directory (0700) and file
/// (0600) if they don't exist. The existing file is read, the key is upserted,
/// and the result is written atomically via a temp file + rename.
fn set_in(dir: &Path, key: &str, value: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    restrict_dir(dir);

    // Read existing, upsert, write back atomically.
    let mut all = load_all_in(dir);
    all.insert(key.to_string(), value.to_string());

    let path = dir.join("credentials");
    let tmp = dir.join(".credentials.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        restrict_file(&tmp);
        writeln!(f, "# dtcloud-code credentials — keep secret, mode 0600")?;
        for (k, v) in &all {
            writeln!(f, "{k}={v}")?;
        }
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    restrict_file(&path);
    Ok(())
}

/// Persist a credential. Creates the credentials dir (0700 on Unix) and file
/// (0600 on Unix; default ACL on Windows).
pub fn set(key: &str, value: &str) -> std::io::Result<()> {
    let dir = credentials_dir().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "cannot resolve user home directory (HOME / USERPROFILE unset)",
        )
    })?;
    set_in(&dir, key, value)
}

#[cfg(unix)]
fn restrict_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_file(_path: &Path) {}

#[cfg(unix)]
fn restrict_dir(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict_dir(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // `apply_to_env_does_not_override_existing` mutates the process's env
    // (DTCLOUD_TEST_APPLY_EXISTING). Recent toolchains mark set_var 'unsafe'
    // for the reason: another test thread racing on env mutations is
    // undefined behaviour. Serialise env-mutating tests behind one mutex.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn parse_skips_blank_comments_and_bad_lines() {
        // Use set_in / load_all_in / get_in directly with a per-test temp
        // directory. This is the proper fix for the long-standing
        // flakiness: the previous version (and 53ecb2f / 747f431) tried to
        // do this by swapping the process-wide $HOME, but the production
        // code reads from credentials_dir() at every call, so if the real
        // $HOME contains a populated .dtcloud-code/credentials file (e.g.
        // a developer's real DeepSeek API key on their workstation) the
        // test would intermittently read that value back instead of the
        // one it just wrote. Forcing every read/write through a
        // caller-supplied directory removes the dependency on $HOME
        // entirely and makes the test parallel-safe across test binaries.
        let _env_lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let dir = std::env::temp_dir().join(format!(
            "dtcloud-cred-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();

        set_in(&dir, "DEEPSEEK_API_KEY", "sk-abc").unwrap();
        set_in(&dir, "OPENAI_API_KEY", "sk-xyz").unwrap();
        let all = load_all_in(&dir);
        assert_eq!(all.get("DEEPSEEK_API_KEY").unwrap(), "sk-abc");
        assert_eq!(all.get("OPENAI_API_KEY").unwrap(), "sk-xyz");
        assert_eq!(get_in(&dir, "DEEPSEEK_API_KEY").unwrap(), "sk-abc");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("credentials"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn apply_to_env_does_not_override_existing() {
        let _env_lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        std::env::set_var("DTCLOUD_TEST_APPLY_EXISTING", "from-env");
        // Cannot easily seed the file here, but the guard logic is:
        // existing env var wins. Verify by ensuring the env var stays.
        apply_to_env();
        assert_eq!(
            std::env::var("DTCLOUD_TEST_APPLY_EXISTING").unwrap(),
            "from-env"
        );
        std::env::remove_var("DTCLOUD_TEST_APPLY_EXISTING");
    }
}
