use super::UpdateReport;

pub(super) fn meta_path_for(component_root: &std::path::Path) -> std::path::PathBuf {
    component_root.join(".dtcloud-meta.json")
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn read_meta(component_root: &std::path::Path) -> Option<UpdateReport> {
    let p = meta_path_for(component_root);
    let data = std::fs::read_to_string(&p).ok()?;
    serde_json::from_str(&data).ok()
}

pub(super) fn write_meta(
    component_root: &std::path::Path,
    report: &UpdateReport,
) -> Result<(), String> {
    let p = meta_path_for(component_root);
    let data =
        serde_json::to_string_pretty(report).map_err(|e| format!("序列化 meta 失败: {e}"))?;
    crate::util::atomic_write_with_mode(&p, data.as_bytes(), 0o600)
        .map_err(|e| format!("写 {} 失败: {e}", p.display()))
}

pub(super) fn short_sha(s: &str) -> String {
    s.chars().take(7).collect()
}
