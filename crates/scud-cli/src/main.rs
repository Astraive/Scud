use std::process::ExitCode;

use scud_adapter_pacman::PacmanBackend;
use scud_runtime_podman::Podman;

fn main() -> ExitCode {
    // On a system without pacman no environment exists, so a package command says so.
    scud_cli::main(
        &[&PacmanBackend::default()],
        "/etc/scud/settings.toml",
        "/var/lib/scud/operations",
        Some(&Podman::default()),
    )
}
