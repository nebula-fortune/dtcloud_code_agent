//! Goal Mode: long-running, resumable tasks (Codex `coordinator` evolution /
//! ZCode Goal Mode / MiMo Goal+Stop).
//!
//! A `Goal` is a user-stated objective that survives across multiple
//! planner→executor turns and process restarts. After each turn the
//! coordinator persists a `Checkpoint` summarising progress; on resume the
//! planner is re-injected with the goal + all prior checkpoints so it can
//! pick up where the previous turn stopped instead of re-planning from zero.
//!
//! Storage: separate `goals.db` under the data dir (schema isolated from
//! `sessions.db` to avoid migration coupling).

use std::path::PathBuf;

/// Goal lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalStatus {
    /// Actively being worked on.
    Active,
    /// Paused by the user; excluded from default resume candidates.
    Paused,
    /// Completed or abandoned.
    Done,
}

impl GoalStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Done => "done",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "done" => Some(Self::Done),
            _ => None,
        }
    }
}

/// A persisted goal.
#[derive(Debug, Clone)]
pub struct Goal {
    pub id: String,
    pub description: String,
    pub status: GoalStatus,
    pub created_at: String,
}

/// A progress snapshot for a goal, appended after each coordinator turn.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub seq: i64,
    pub summary: String,
    pub created_at: String,
}

/// Lightweight info returned by [`list_goals`].
#[derive(Debug, Clone)]
pub struct GoalInfo {
    pub id: String,
    pub description: String,
    pub status: GoalStatus,
    pub checkpoint_count: usize,
    pub last_activity: String,
}

// --- storage helpers (mirror session_store's pattern) ---

fn data_dir() -> PathBuf {
    // Honour an explicit override first (used by tests to isolate the goals DB
    // without mutating process-global HOME, which would race with other core
    // tests like session_store / worktree that read real HOME).
    if let Ok(d) = std::env::var("DTCLOUD_CODE_HOME") {
        let p = PathBuf::from(d);
        std::fs::create_dir_all(&p).ok();
        return p;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join(".dtcloud-code");
    std::fs::create_dir_all(&dir).ok();
    dir
}

fn db_path() -> PathBuf {
    data_dir().join("goals.db")
}

fn with_db<F, T>(f: F) -> std::io::Result<T>
where
    F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
{
    let conn = rusqlite::Connection::open(db_path())
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS goals (
            id          TEXT PRIMARY KEY,
            description TEXT NOT NULL,
            status      TEXT NOT NULL DEFAULT 'active',
            created_at  TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE TABLE IF NOT EXISTS goal_checkpoints (
            goal_id     TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            summary     TEXT NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (goal_id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_gc_goal ON goal_checkpoints(goal_id);",
    )
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    f(&conn).map_err(|e| std::io::Error::other(e.to_string()))
}

/// Mint a goal ID. Same shape as `session_store::new_session_id` so goals and
/// sessions share a namespace convention without colliding (different DBs).
#[must_use]
pub fn new_goal_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let nanos = dur.subsec_nanos() as u64;
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seq;
    let suffix = mixed & 0xFFFF_FFFF;
    format!("goal-{secs}-{suffix:08x}")
}

/// Persist a new goal and return its assigned ID.
pub fn create_goal(description: &str) -> std::io::Result<String> {
    let id = new_goal_id();
    with_db(|conn| {
        conn.execute(
            "INSERT INTO goals (id, description) VALUES (?1, ?2)",
            rusqlite::params![id, description],
        )
    })?;
    Ok(id)
}

/// Load a single goal by ID. Returns `None` if not found.
#[must_use]
pub fn load_goal(id: &str) -> Option<Goal> {
    with_db(|conn| {
        let mut stmt =
            conn.prepare("SELECT id, description, status, created_at FROM goals WHERE id = ?1")?;
        Ok(stmt
            .query_row(rusqlite::params![id], |row| {
                let status_str: String = row.get(2)?;
                Ok(Goal {
                    id: row.get(0)?,
                    description: row.get(1)?,
                    status: GoalStatus::parse(&status_str).unwrap_or(GoalStatus::Active),
                    created_at: row.get(3)?,
                })
            })
            .ok())
    })
    .ok()
    .flatten()
}

/// List goals, optionally filtered by status. Newest first.
#[must_use]
pub fn list_goals(status: Option<GoalStatus>) -> Vec<GoalInfo> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT g.id, g.description, g.status, g.created_at,
                    (SELECT COUNT(*) FROM goal_checkpoints WHERE goal_id = g.id) AS ck,
                    COALESCE((SELECT MAX(created_at) FROM goal_checkpoints WHERE goal_id = g.id), g.created_at) AS last
             FROM goals g
             WHERE (?1 = '' OR g.status = ?1)
             ORDER BY last DESC",
        )?;
        let filter = status.map(GoalStatus::as_str).unwrap_or("");
        let rows = stmt
            .query_map(rusqlite::params![filter], |row| {
                let status_str: String = row.get(2)?;
                Ok(GoalInfo {
                    id: row.get(0)?,
                    description: row.get(1)?,
                    status: GoalStatus::parse(&status_str).unwrap_or(GoalStatus::Active),
                    checkpoint_count: row.get::<_, i64>(4)? as usize,
                    last_activity: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<GoalInfo>>>()
            .unwrap_or_default();
        Ok(rows)
    })
    .unwrap_or_default()
}

/// Change a goal's status (e.g. mark done after the user confirms completion).
pub fn set_goal_status(id: &str, status: GoalStatus) -> std::io::Result<()> {
    with_db(|conn| {
        conn.execute(
            "UPDATE goals SET status = ?1 WHERE id = ?2",
            rusqlite::params![status.as_str(), id],
        )
    })?;
    Ok(())
}

/// Append a progress checkpoint to a goal, returning the assigned seq.
pub fn append_checkpoint(goal_id: &str, summary: &str) -> std::io::Result<i64> {
    let seq: i64 = with_db(|conn| {
        let max: Option<i64> = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM goal_checkpoints WHERE goal_id = ?1",
                rusqlite::params![goal_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        Ok(max.unwrap_or(1))
    })?;
    with_db(|conn| {
        conn.execute(
            "INSERT INTO goal_checkpoints (goal_id, seq, summary) VALUES (?1, ?2, ?3)",
            rusqlite::params![goal_id, seq, summary],
        )
    })?;
    Ok(seq)
}

/// Load all checkpoints for a goal, oldest first.
pub fn load_checkpoints(goal_id: &str) -> std::io::Result<Vec<Checkpoint>> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT seq, summary, created_at FROM goal_checkpoints
             WHERE goal_id = ?1 ORDER BY seq ASC",
        )?;
        let rows = stmt
            .query_map(rusqlite::params![goal_id], |row| {
                Ok(Checkpoint {
                    seq: row.get(0)?,
                    summary: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<Checkpoint>>>()?;
        Ok(rows)
    })
}

/// Render a goal + its checkpoints as a compact prompt block the planner
/// consumes on resume. Pure function (testable without a DB).
#[must_use]
pub fn render_goal_context(goal: &Goal, checkpoints: &[Checkpoint]) -> String {
    let mut out = format!(
        "# Goal (resumable)\n\
         You are resuming a long-running task. Do NOT redo completed work — \
         read the progress log below and continue from where it stopped.\n\n\
         ## Objective\n{}\n\n\
         ## Status\n{}",
        goal.description,
        goal.status.as_str()
    );
    if checkpoints.is_empty() {
        out.push_str("\n\n## Progress so far\n(none — this is the first turn for this goal)");
    } else {
        out.push_str("\n\n## Progress so far");
        for ck in checkpoints {
            out.push_str(&format!("\n{}. [{}] {}", ck.seq, ck.created_at, ck.summary));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Global mutex serializing goal tests. Env vars are process-global, so
    /// even with a per-test `DTCLOUD_CODE_HOME` override, two goal tests
    /// running in parallel would clobber each other's override. The lock
    /// ensures only one goal test mutates the env at a time. (Same pattern as
    /// memory_tools / project_instructions / config test suites.)
    static GOAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// RAII helper: point `DTCLOUD_CODE_HOME` at a unique temp dir for the
    /// duration of the test, restoring it on drop. We deliberately do NOT
    /// mutate `HOME` — that would race with other core-crate tests
    /// (`session_store`, `worktree`) that read the real `~/.dtcloud-code`.
    struct ScopedGoalHome {
        prev: Option<String>,
        _guard: std::sync::MutexGuard<'static, ()>,
        path: PathBuf,
    }

    impl ScopedGoalHome {
        fn new(label: &str) -> Self {
            let guard = GOAL_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut p = std::env::temp_dir();
            p.push(format!(
                "dtcloud-goal-home-{}-{}-{}",
                std::process::id(),
                label,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&p).unwrap();
            let prev = std::env::var("DTCLOUD_CODE_HOME").ok();
            std::env::set_var("DTCLOUD_CODE_HOME", &p);
            Self {
                prev,
                _guard: guard,
                path: p,
            }
        }
    }

    impl Drop for ScopedGoalHome {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("DTCLOUD_CODE_HOME", v),
                None => std::env::remove_var("DTCLOUD_CODE_HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn goal_id_has_prefix_and_shape() {
        let id = new_goal_id();
        assert!(id.starts_with("goal-"), "id={id}");
        let rest = &id[5..];
        let (_secs, suffix) = rest.split_once('-').expect("needs second dash");
        assert_eq!(suffix.len(), 8);
    }

    #[test]
    fn goal_id_uniqueness() {
        let mut ids = Vec::with_capacity(500);
        for _ in 0..500 {
            ids.push(new_goal_id());
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 500, "goal IDs collided");
    }

    #[test]
    fn create_load_round_trip() {
        let _h = ScopedGoalHome::new("create");
        let id = create_goal("refactor the auth module").unwrap();
        let g = load_goal(&id).expect("goal must exist");
        assert_eq!(g.id, id);
        assert_eq!(g.description, "refactor the auth module");
        assert_eq!(g.status, GoalStatus::Active);
    }

    #[test]
    fn load_missing_goal_returns_none() {
        let _h = ScopedGoalHome::new("missing");
        assert!(load_goal("goal-does-not-exist").is_none());
    }

    #[test]
    fn status_transitions_persist() {
        let _h = ScopedGoalHome::new("status");
        let id = create_goal("ship v2").unwrap();
        set_goal_status(&id, GoalStatus::Done).unwrap();
        let g = load_goal(&id).unwrap();
        assert_eq!(g.status, GoalStatus::Done);

        set_goal_status(&id, GoalStatus::Paused).unwrap();
        let g = load_goal(&id).unwrap();
        assert_eq!(g.status, GoalStatus::Paused);
    }

    #[test]
    fn checkpoints_append_and_load_in_order() {
        let _h = ScopedGoalHome::new("ck");
        let id = create_goal("multi-turn goal").unwrap();
        assert_eq!(append_checkpoint(&id, "did step 1").unwrap(), 1);
        assert_eq!(append_checkpoint(&id, "did step 2").unwrap(), 2);
        assert_eq!(append_checkpoint(&id, "did step 3").unwrap(), 3);

        let cks = load_checkpoints(&id).unwrap();
        assert_eq!(cks.len(), 3);
        assert_eq!(cks[0].seq, 1);
        assert_eq!(cks[0].summary, "did step 1");
        assert_eq!(cks[2].seq, 3);
        assert_eq!(cks[2].summary, "did step 3");
    }

    #[test]
    fn list_goals_filters_by_status() {
        let _h = ScopedGoalHome::new("list");
        let a = create_goal("active one").unwrap();
        let b = create_goal("done one").unwrap();
        set_goal_status(&b, GoalStatus::Done).unwrap();
        let _c = create_goal("active two").unwrap();

        let all = list_goals(None);
        assert_eq!(all.len(), 3);

        let active = list_goals(Some(GoalStatus::Active));
        assert_eq!(active.len(), 2);
        assert!(active.iter().any(|g| g.id == a));

        let done = list_goals(Some(GoalStatus::Done));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, b);
    }

    #[test]
    fn list_goals_includes_checkpoint_count_and_last_activity() {
        let _h = ScopedGoalHome::new("listmeta");
        let id = create_goal("with checkpoints").unwrap();
        append_checkpoint(&id, "first").unwrap();
        append_checkpoint(&id, "second").unwrap();

        let info = list_goals(None)
            .into_iter()
            .find(|g| g.id == id)
            .unwrap();
        assert_eq!(info.checkpoint_count, 2);
        assert!(!info.last_activity.is_empty());
    }

    #[test]
    fn render_goal_context_with_and_without_checkpoints() {
        let goal = Goal {
            id: "goal-x".into(),
            description: "fix all clippy lints".into(),
            status: GoalStatus::Active,
            created_at: "2026-07-04 00:00:00".into(),
        };

        let empty = render_goal_context(&goal, &[]);
        assert!(empty.contains("first turn for this goal"));
        assert!(empty.contains("fix all clippy lints"));

        let cks = vec![
            Checkpoint {
                seq: 1,
                summary: "fixed crate A".into(),
                created_at: "2026-07-04 01:00:00".into(),
            },
            Checkpoint {
                seq: 2,
                summary: "fixed crate B".into(),
                created_at: "2026-07-04 02:00:00".into(),
            },
        ];
        let with = render_goal_context(&goal, &cks);
        assert!(with.contains("Do NOT redo completed work"));
        assert!(with.contains("1. [2026-07-04 01:00:00] fixed crate A"));
        assert!(with.contains("2. [2026-07-04 02:00:00] fixed crate B"));
    }
}
