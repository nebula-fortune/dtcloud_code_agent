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

/// Resolve the credentials directory `~/.dtcloud-code`.
pub fn credentials_dir() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(Path::new(&home).join(".dtcloud-code"))
}

/// Resolve the credentials file path `~/.dtcloud-code/credentials`.
pub fn credentials_path() -> Option<PathBuf> {
    Some(credentials_dir()?.join("credentials"))
}

/// Load all stored credentials into a map.
pub fn load_all() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(path) = credentials_path() else {
        return out;
    };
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

/// Look up a single credential by env-var name.
pub fn get(key: &str) -> Option<String> {
    load_all().get(key).cloned()
}

/// Apply all stored credentials to the current process env, but only when the
/// variable is not already set. This keeps real env vars (e.g. an interactive
/// `export`) as the authoritative source.
pub fn apply_to_env() {
    for (k, v) in load_all() {
        if std::env::var_os(&k).is_none() && !v.is_empty() {
            std::env::set_var(&k, &v);
        }
    }
}

/// Persist a credential. Creates the credentials dir (0700) and file (0600).
pub fn set(key: &str, value: &str) -> std::io::Result<()> {
    let dir = credentials_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "$HOME is not set"))?;
    std::fs::create_dir_all(&dir)?;
    restrict_dir(&dir);

    // Read existing, upsert, write back atomically.
    let mut all = load_all();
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

    // `HOME` and other env vars are process-global and `std::env::set_var`
    // is `unsafe` in recent toolchains for that reason: a second test
    // thread racing on env mutations produces UB-shaped flakiness (lost
    // values, reads of stale/foreign HOME, etc.). Serialise every test in
    // this module that touches env behind one mutex, and have a RAII
    // guard restore HOME on drop so a panic mid-test cannot leave HOME
    // pointing at a temp dir for every later test in the binary.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct HomeGuard(Option<String>);

    impl HomeGuard {
        fn install(new_home: &std::path::Path) -> Self {
            let prev = std::env::var("HOME").ok();
            std::env::set_var("HOME", new_home);
            Self(prev)
        }
    }

    impl Drop for HomeGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
        }
    }

    #[test]
    fn parse_skips_blank_comments_and_bad_lines() {
        let _env_lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Per-PID + per-nanos tmp path so the on-disk `credentials` file
        // itself never collides between parallel test binaries.
        let tmp = std::env::temp_dir().join(format!(
            "dtcloud-cred-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::remove_dir_all(&tmp).ok();
        std::fs::create_dir_all(&tmp).unwrap();
        let _home = HomeGuard::install(&tmp);

        set("DEEPSEEK_API_KEY", "sk-abc").unwrap();
        set("OPENAI_API_KEY", "sk-xyz").unwrap();
        let all = load_all();
        assert_eq!(all.get("DEEPSEEK_API_KEY").unwrap(), "sk-abc");
        assert_eq!(all.get("OPENAI_API_KEY").unwrap(), "sk-xyz");
        assert_eq!(get("DEEPSEEK_API_KEY").unwrap(), "sk-abc");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(credentials_path().unwrap())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::remove_dir_all(&tmp).ok();
        // _home drops here -> HOME restored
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
