//! Text for people. Programs read the JSON envelope instead.

use std::fmt::Display;

use scud_core::{EffectiveSettings, Envelope, Payload, Setting};

/// Replaces control characters, so text from a backend cannot drive the terminal.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

pub fn render(envelope: &Envelope) -> String {
    let place = envelope.target.as_ref().map_or_else(String::new, |target| {
        format!(
            " in {} (generation {})",
            target.environment_id, target.generation.0
        )
    });
    let lines = match &envelope.payload {
        Some(Payload::Search { candidates }) if candidates.is_empty() => {
            vec![format!("No matching packages{place}.")]
        }
        Some(Payload::Search { candidates }) => candidates
            .iter()
            .map(|found| {
                format!(
                    "{}/{}/{} {} {}",
                    found.source_id, found.repository, found.name, found.version_raw, found.arch
                )
            })
            .collect(),
        Some(Payload::Inventory { packages }) if packages.is_empty() => {
            vec![format!("No installed packages{place}.")]
        }
        Some(Payload::Inventory { packages }) => packages
            .iter()
            .map(|package| format!("{} {} {}", package.name, package.version_raw, package.arch))
            .collect(),
        Some(Payload::Settings(settings)) => settings_lines(settings),
        None => Vec::new(),
    };
    lines.iter().map(|line| plain(line) + "\n").collect()
}

fn settings_lines(settings: &EffectiveSettings) -> Vec<String> {
    let mut lines = setting_lines("scope", &settings.scope);
    match &settings.environment {
        Some(environment) => lines.extend(setting_lines("environment", environment)),
        None => lines.push("environment is not set".to_owned()),
    }
    let Some(sources) = &settings.sources else {
        lines.push("sources are not restricted".to_owned());
        return lines;
    };
    let permitted: Vec<_> = sources
        .permitted
        .iter()
        .map(|source| source.as_str())
        .collect();
    lines.push(match permitted.as_slice() {
        [] => "no source is permitted".to_owned(),
        _ => format!("sources = {}", permitted.join(", ")),
    });
    lines.extend(
        sources
            .limits
            .iter()
            .map(|limit| format!("  limited by {}", limit.origin)),
    );
    lines.extend(sources.refused.iter().map(|refused| {
        format!(
            "  {} is requested by {} but excluded by {}",
            refused.source_id, refused.requested_by, refused.excluded_by
        )
    }));
    lines
}

fn setting_lines<T: Display>(name: &str, setting: &Setting<T>) -> Vec<String> {
    let mut lines = vec![format!(
        "{name} = {}, from {}",
        setting.value, setting.origin
    )];
    lines.extend(
        setting
            .overridden
            .iter()
            .map(|lost| format!("  overrides {}, from {}", lost.value, lost.origin)),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_text_cannot_drive_the_terminal() {
        assert_eq!(plain("jq\u{1b}[2J\n1.7"), "jq\u{fffd}[2J\u{fffd}1.7");
    }
}
