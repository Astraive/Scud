use std::process::ExitCode;

fn main() -> ExitCode {
    // No native adapter exists yet, so every package command reports an unconfigured target.
    scud_cli::main(&[], "/etc/scud/settings.toml")
}
