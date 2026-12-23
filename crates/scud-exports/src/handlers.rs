//! `mimeapps.list`: which desktop entry opens a type of file.

use std::{
    fs, io,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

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

/// The desktop entry of an export.
pub fn entry(name: &str) -> String {
    format!("{name}.desktop")
}

/// The entries of a value. The first one counts.
fn entries(value: &str) -> impl Iterator<Item = &str> {
    let entries = value.split(';').map(str::trim);
    entries.filter(|entry| !entry.is_empty())
}

/// A value without one entry, or `instead` if there was no other one.
pub fn without(value: &str, name: &str, instead: Option<&str>) -> Option<String> {
    let own = entry(name);
    if entries(value).all(|entry| entry != own) {
        return Some(value.to_owned());
    }
    let left: Vec<_> = entries(value).filter(|entry| *entry != own).collect();
    match left.is_empty() {
        true => instead.map(str::to_owned),
        false => Some(left.join(";") + ";"),
    }
}

/// The entry that opens a type now, and the file that says so.
pub fn current(places: &Places, mime_type: &str) -> Result<Option<(String, PathBuf)>> {
    for path in std::iter::once(&places.handlers).chain(&places.system_handlers) {
        let text = read(path)?;
        let mut found = find(&text, mime_type).into_iter();
        if let Some(entry) = found.find_map(|(_, value)| entries(value).next()) {
            return Ok(Some((entry.to_owned(), path.clone())));
        }
    }
    Ok(None)
}

/// Writes the user's choice and returns the one before, if the user had one.
pub fn choose(places: &Places, mime_type: &str, name: &str) -> Result<Option<String>> {
    let text = read(&places.handlers)?;
    let line = format!("{mime_type}={}", entry(name));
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
    let is_own = |value: &str| entries(value).eq([entry(name).as_str()]);
    let found = find(&text, &chosen.mime_type).filter(|(_, value)| is_own(value));
    let Some((number, _)) = found else {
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
    replace(&places.handlers, text.as_bytes()).map_err(files)
}

/// Replaces the user's own file. It keeps its mode, and a link to it stays a link.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = match fs::canonicalize(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if path.is_symlink() {
                let reason = format!("{} is a link to a file that is not there", path.display());
                return Err(io::Error::other(reason));
            }
            return place(path, bytes, 0o644, RenameFlags::empty());
        }
        found => found?,
    };
    let permissions = fs::metadata(&target)?.permissions();
    place(
        &target,
        bytes,
        permissions.mode() & 0o777,
        RenameFlags::empty(),
    )?;
    // A new file has only those bits that the umask allows.
    fs::set_permissions(&target, permissions)
}
