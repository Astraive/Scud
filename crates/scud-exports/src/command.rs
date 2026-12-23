use std::path::Path;

use scud_core::{ExportId, Provider, Userland};

use crate::{Contents, Places};

/// The name that a command gets by itself: `jq-ubuntu-24.04`. It says where the program is from,
/// so it never is the name of the host's own command.
pub fn command_name(executable: &str, userland: Option<&Userland>) -> String {
    let own = executable.rsplit('/').next().unwrap_or(executable);
    match userland {
        Some(userland) => format!("{own}-{}-{}", userland.distribution, userland.release),
        None => format!("{own}-scud"),
    }
}

/// A script that hands its arguments on as they are. It has no version in it, so that an update
/// of the package does not change it.
pub fn contents(id: &ExportId, name: &str, provider: &Provider, places: &Places) -> Contents {
    let text = format!(
        "#!/bin/sh\n# Made by Scud. `scud unexport {name}` removes it.\n# {} of {}:{} in {}\n\
         exec {} launch {id} -- \"$@\"\n",
        provider.executable,
        provider.source_id,
        provider.package,
        provider.environment_id,
        quoted(&places.launcher)
    );
    Contents {
        path: places.commands.join(name),
        bytes: text.into_bytes(),
        mode: 0o755,
    }
}

/// One word for the shell.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}
