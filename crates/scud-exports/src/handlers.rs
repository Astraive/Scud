//! `mimeapps.list`: which desktop entry opens a type of file.

use std::{fs, io::ErrorKind, path::PathBuf};

use rustix::fs::RenameFlags;
use scud_core::DefaultHandler;

use crate::{Places, Result, files, place};

const GROUP: &str = "[Default Applications]";

/// The line of a type in the group of the defaults, and its value.
fn find<'t>(text: &'t str, mime_type: &str) -> Option<(usize, &'t str)> {
    let mut is_inside = false;
    text.lines().enumerate().find_map(|(number, line)| {
        if line.starts_with('[') {
            is_inside = line.trim_end() == GROUP;
        }
        let (key, value) = line.split_once('=')?;
        (is_inside && key.trim() == mime_type).then_some((number, value.trim()))
    })
}

fn read(path: &PathBuf) -> Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        read => read.map_err(files),
    }
}

/// The first entry counts.
fn first(value: &str) -> Option<String> {
    let mut entries = value.split(';').map(str::trim);
    entries.find(|entry| !entry.is_empty()).map(str::to_owned)
}

/// The entry that opens a type now, and the file that says so.
pub fn current(places: &Places, mime_type: &str) -> Result<Option<(String, PathBuf)>> {
    for path in std::iter::once(&places.handlers).chain(&places.system_handlers) {
        let text = read(path)?;
        if let Some(entry) = find(&text, mime_type).and_then(|(_, value)| first(value)) {
            return Ok(Some((entry, path.clone())));
        }
    }
    Ok(None)
}

/// Writes the user's choice and returns the one before, if the user had one.
pub fn choose(places: &Places, mime_type: &str, name: &str) -> Result<Option<String>> {
    let text = read(&places.handlers)?;
    let line = format!("{mime_type}={name}.desktop");
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    let before = find(&text, mime_type).map(|(number, value)| (number, value.to_owned()));
    match &before {
        Some((number, _)) => lines[*number] = line,
        None => match lines.iter().position(|line| line.trim_end() == GROUP) {
            Some(group) => lines.insert(group + 1, line),
            None => lines.extend([GROUP.to_owned(), line]),
        },
    }
    write(places, &lines)?;
    Ok(before.map(|(_, value)| value))
}

/// Brings the choice of before back, unless the user has made another one since.
pub fn restore(places: &Places, chosen: &DefaultHandler, name: &str) -> Result<()> {
    let text = read(&places.handlers)?;
    let own = format!("{name}.desktop");
    let Some((number, _)) = find(&text, &chosen.mime_type).filter(|(_, value)| *value == own)
    else {
        return Ok(());
    };
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    match &chosen.replaced {
        Some(before) => lines[number] = format!("{}={before}", chosen.mime_type),
        None => drop(lines.remove(number)),
    }
    write(places, &lines)
}

fn write(places: &Places, lines: &[String]) -> Result<()> {
    let text = lines.join("\n") + "\n";
    place(
        &places.handlers,
        text.as_bytes(),
        0o644,
        RenameFlags::empty(),
    )
    .map_err(files)
}
