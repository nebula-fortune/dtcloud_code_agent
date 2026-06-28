//! First-run setup wizard: 3-step interactive configuration.

use std::io::{self, BufRead, Write};

/// Run the first-run wizard.
pub fn first_run_wizard() -> Result<(), String> {
    eprintln!("\n\x1b[1m╔══════════════════════════════════════╗\x1b[0m");
    eprintln!("\x1b[1m║   Welcome to Reasonix! Let's set up.  ║\x1b[0m");
    eprintln!("\x1b[1m╚══════════════════════════════════════╝\x1b[0m\n");

    // Step 1: Language.
    eprintln!("\x1b[1mStep 1/3: Language\x1b[0m");
    eprintln!("  1) English");
    eprintln!("  2) 中文");
    eprint!("\n  Select [1]: ");
    io::stderr().flush().map_err(|e| e.to_string())?;

    let mut input = String::new();
    io::stdin().lock().read_line(&mut input).map_err(|e| e.to_string())?;
    let lang = match input.trim() {
        "2" => "zh",
        _ => "en",
    };

    // Step 2: Provider.
    eprintln!("\n\x1b[1mStep 2/3: AI Provider\x1b[0m");
    let presets = reasonix_core::provider_presets::list_presets();
    for (i, (_, desc)) in presets.iter().enumerate() {
        eprintln!("  {}) {}", i + 1, desc);
    }
    eprintln!("  {}) Custom OpenAI-compatible", presets.len() + 1);
    eprint!("\n  Select [1]: ");
    io::stderr().flush().map_err(|e| e.to_string())?;

    input.clear();
    io::stdin().lock().read_line(&mut input).map_err(|e| e.to_string())?;

    let (name, kind, base_url, model, api_key_env): (String,String,String,String,String) = {
        let choice: usize = input.trim().parse().unwrap_or(1);
        if choice >= 1 && choice <= presets.len() {
            let (preset_name, _) = presets[choice - 1];
            let preset = reasonix_core::provider_presets::get_preset(preset_name).unwrap();
            (preset_name.into(), preset.kind, preset.base_url, preset.model, preset.api_key_env)
        } else {
            eprint!("  Base URL: ");
            io::stderr().flush().map_err(|e| e.to_string())?;
            let mut url = String::new();
            io::stdin().lock().read_line(&mut url).map_err(|e| e.to_string())?;
            eprint!("  Model: ");
            io::stderr().flush().map_err(|e| e.to_string())?;
            let mut m = String::new();
            io::stdin().lock().read_line(&mut m).map_err(|e| e.to_string())?;
            eprint!("  API key env var: ");
            io::stderr().flush().map_err(|e| e.to_string())?;
            let mut env_var = String::new();
            io::stdin().lock().read_line(&mut env_var).map_err(|e| e.to_string())?;
            ("custom".into(), "openai".into(), url.trim().into(), m.trim().into(), env_var.trim().into())
        }
    };

    // Step 3: Confirm.
    eprintln!("\n\x1b[1mStep 3/3: Confirm\x1b[0m");
    eprintln!("  Provider: {} ({})", name, model);
    eprintln!("  API key env: {}", api_key_env);
    eprint!("\n  Create config? [Y/n]: ");
    io::stderr().flush().map_err(|e| e.to_string())?;

    input.clear();
    io::stdin().lock().read_line(&mut input).map_err(|e| e.to_string())?;
    if input.trim().eq_ignore_ascii_case("n") {
        eprintln!("Cancelled.");
        return Ok(());
    }

    // Write reasonix.toml.
    let lang_line = if lang == "zh" { "language = \"zh\"\n" } else { "" };
    let content = format!(
        r#"{lang_line}default_model = "{name}"

[[providers]]
name        = "{name}"
kind        = "{kind}"
base_url    = "{base_url}"
model       = "{model}"
api_key_env = "{api_key_env}"

[tools]
enabled = []
bash_timeout_seconds = 120

[permissions]
mode  = "ask"
deny  = ["Bash(rm -rf*)", "Bash(git push*)"]
allow = []
"#
    );

    std::fs::write("reasonix.toml", &content).map_err(|e| format!("write failed: {}", e))?;

    eprintln!("\n\x1b[32m✓ Created reasonix.toml\x1b[0m");
    eprintln!("  Set your API key: export {}=sk-...", api_key_env);
    eprintln!("  Then run: reasonix chat");
    Ok(())
}
