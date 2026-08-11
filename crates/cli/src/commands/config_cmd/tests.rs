use super::config_file::write_feature_toggles;

#[test]
fn feature_toggles_preserve_unrelated_config_and_comments() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dtcloud-code.toml");
    std::fs::write(
        &path,
        "# keep this comment\ncustom = \"value\"\n\n[capabilities]\nrouter_enabled = false\n",
    )
    .unwrap();

    write_feature_toggles(&path, true, true, false).unwrap();

    let output = std::fs::read_to_string(&path).unwrap();
    assert!(output.contains("# keep this comment"));
    assert!(output.contains("custom = \"value\""));
    let parsed: toml_edit::DocumentMut = output.parse().unwrap();
    assert_eq!(
        parsed["capabilities"]["router_enabled"].as_bool(),
        Some(true)
    );
    assert_eq!(parsed["fallback"]["enabled"].as_bool(), Some(true));
}

#[test]
fn feature_toggles_create_missing_config_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dtcloud-code.toml");

    write_feature_toggles(&path, false, true, true).unwrap();

    let output = std::fs::read_to_string(&path).unwrap();
    let parsed: toml_edit::DocumentMut = output.parse().unwrap();
    assert_eq!(
        parsed["capabilities"]["calibration_enabled"].as_bool(),
        Some(true)
    );
    assert_eq!(
        parsed["fallback"]["circuit_threshold"].as_integer(),
        Some(3)
    );
}

#[test]
fn feature_toggles_leave_malformed_config_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dtcloud-code.toml");
    let malformed = "[capabilities\nrouter_enabled = true\n";
    std::fs::write(&path, malformed).unwrap();

    let error = write_feature_toggles(&path, false, false, false).unwrap_err();

    assert!(error.to_string().contains("原文件未修改"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), malformed);
}

#[test]
fn feature_toggles_propagate_read_errors() {
    let dir = tempfile::tempdir().unwrap();

    let error = write_feature_toggles(dir.path(), true, true, true).unwrap_err();

    assert!(error.to_string().contains("读取"));
}
