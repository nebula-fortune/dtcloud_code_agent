//! `dtcode update` subcommand: managed DTCloud / company-ai-rules version lifecycle.

use dtcloud_code_core::dtcloud::{
    check_company_ai_rules_update, check_dtcloud_update, pin_company_ai_rules, pin_dtcloud,
    update_company_ai_rules, update_dtcloud, UpdateReport,
};

pub async fn run(
    component: Option<&str>,
    check_only: bool,
    strict: bool,
    pin: Option<&str>,
) -> anyhow::Result<()> {
    let targets: Vec<&str> = match component {
        Some(c) => vec![c],
        None => vec!["dtcloud", "company-ai-rules"],
    };

    let mut all_ok = true;
    for c in &targets {
        let result: anyhow::Result<UpdateReport> = match (*c, check_only, &pin) {
            ("dtcloud", true, _) => check_dtcloud_update().map_err(|e| anyhow::anyhow!(e)),
            ("dtcloud", false, None) => update_dtcloud(strict).map_err(|e| anyhow::anyhow!(e)),
            ("dtcloud", false, Some(sha)) => pin_dtcloud(sha).map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", true, _) => check_company_ai_rules_update().map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", false, None) => update_company_ai_rules(strict).map_err(|e| anyhow::anyhow!(e)),
            ("company-ai-rules", false, Some(sha)) => pin_company_ai_rules(sha).map_err(|e| anyhow::anyhow!(e)),
            (other, _, _) => {
                eprintln!("⚠ 未知组件: {other}（仅支持 dtcloud / company-ai-rules）");
                all_ok = false;
                continue;
            }
        };
        match result {
            Ok(r) => print_report(&r),
            Err(e) => {
                eprintln!("❌ {c}: {e}");
                all_ok = false;
            }
        }
    }
    if strict && !all_ok {
        std::process::exit(2);
    }
    Ok(())
}

fn print_report(r: &UpdateReport) {
    eprintln!(
        "📦 {}: {} → {} ({})",
        r.component,
        if r.local_before.is_empty() || r.local_before == "unknown" { "fresh".to_string() } else { r.local_before.clone() },
        r.local_after,
        match r.status {
            dtcloud_code_core::dtcloud::UpdateStatus::UpToDate => "up-to-date",
            dtcloud_code_core::dtcloud::UpdateStatus::Updated => "updated",
            dtcloud_code_core::dtcloud::UpdateStatus::Diverged => "diverged",
            dtcloud_code_core::dtcloud::UpdateStatus::Failed(_) => "failed",
        }
    );
    if !r.tags.is_empty() {
        eprintln!("   tags: {}", r.tags.join(", "));
    }
    if r.pinned {
        eprintln!("   📌 pinned (.dtcloud.lock written)");
    }
}
