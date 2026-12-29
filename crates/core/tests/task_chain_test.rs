use dtcloud_code_core::task_registry;
use std::fs;
use std::path::Path;

#[test]
fn test_task_registry_lifecycle() {
    let conn = task_registry::init_registry().unwrap();
    let task = task_registry::TaskRecord {
        id: "test-uuid-lifecycle".to_string(),
        type_name: "install".to_string(),
        status: "pending".to_string(),
        payload: r#"{"task": "test"}"#.to_string(),
        parent_id: Some("parent-uuid".to_string()),
        session_id: None,
        error: None,
        created_at: chrono::Utc::now().to_rfc3339(),
        finished_at: None,
        tokens_prompt: None,
        tokens_completion: None,
        last_activity: None,
        result_ref: None,
    };

    task_registry::create_task(&conn, &task).unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid-lifecycle").unwrap();
    assert!(fetched.is_some());
    assert_eq!(fetched.unwrap().status, "pending");

    task_registry::update_status(&conn, "test-uuid-lifecycle", "running").unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid-lifecycle").unwrap();
    assert_eq!(fetched.unwrap().status, "running");

    task_registry::update_status(&conn, "test-uuid-lifecycle", "blocked").unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid-lifecycle").unwrap();
    assert_eq!(fetched.unwrap().status, "blocked");

    task_registry::update_status(&conn, "test-uuid-lifecycle", "done").unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid-lifecycle").unwrap();
    assert_eq!(fetched.unwrap().status, "done");
}

#[test]
fn test_task_file_write_and_read() {
    let temp_dir = Path::new(&std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string()))
        .join("dtcode-task-chain-test");
    fs::create_dir_all(&temp_dir).unwrap();

    let task_file = temp_dir.join("test-task.json");
    let content = r#"{"id":"test-uuid","status":"pending","payload":{},"parent_id":"parent"}"#;
    fs::write(&task_file, content).unwrap();

    let read = fs::read_to_string(&task_file).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&read).unwrap();
    assert_eq!(parsed["id"].as_str().unwrap(), "test-uuid");
    assert_eq!(parsed["status"].as_str().unwrap(), "pending");

    fs::remove_dir_all(&temp_dir).unwrap();
}
