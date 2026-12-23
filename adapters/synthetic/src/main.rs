//! The `scud` command line over a fixture, for tests that need a real process.

use std::{env, error::Error, fs, path::PathBuf, process::ExitCode};

use scud_adapter_synthetic::SyntheticBackend;

fn main() -> Result<ExitCode, Box<dyn Error>> {
    let fixture = fs::read_to_string(env::var("SCUD_SYNTHETIC_FIXTURE")?)?;
    let backend = SyntheticBackend::from_json(&fixture)?;
    let system_settings = PathBuf::from(env::var("SCUD_SYNTHETIC_SYSTEM_SETTINGS")?);
    let operations = env::var("SCUD_SYNTHETIC_OPERATIONS").unwrap_or_default();
    Ok(scud_cli::main(
        &[&backend],
        system_settings,
        operations,
        None,
    ))
}
