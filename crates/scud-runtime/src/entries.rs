//! What an installed package of a started root offers to people, whichever package manager keeps it.

use scud_core::EntryPoints;

use crate::roots::{Progress, Result, Root, malformed};

/// Prints every file of `$files` in the places of commands, desktop files and icons. A command has
/// to be an executable file, or a link to one.
const KINDS: &str = r#"printf '%s\n' "$files" | while IFS= read -r path; do
    case $path in
        /bin/*/* | /sbin/*/* | /usr/bin/*/* | /usr/sbin/*/* | /usr/games/*/*) ;;
        /bin/* | /sbin/* | /usr/bin/* | /usr/sbin/* | /usr/games/*)
            if test -f "$path" && test -x "$path"; then printf 'command %s\n' "$path"; fi ;;
        /usr/share/applications/*.desktop)
            if test -f "$path"; then printf 'desktop %s\n' "$path"; fi ;;
        /usr/share/icons/hicolor/*/apps/*.png | /usr/share/pixmaps/*.png)
            if test -f "$path"; then printf 'icon %s\n' "$path"; fi ;;
    esac
done"#;

/// Prints a file that is not larger than the limit.
const READ: &str = r#"test "$(stat -L -c %s "$1")" -le "$2" && base64 -w 0 "$1""#;

impl Root<'_> {
    /// The programs, desktop files and icons of a package. `list` is the command that prints the
    /// files of the package `$1`. That list is the only source, so a program that something else
    /// put there is none of its commands. Without it this fails.
    pub fn entries(&self, list: &str, package: &str, progress: Progress) -> Result<EntryPoints> {
        let mut found = EntryPoints::default();
        for line in self
            .script(&examination(list), &[package], progress)?
            .lines()
        {
            let (kind, path) = line.split_once(' ').ok_or_else(malformed)?;
            let list = match kind {
                "command" => &mut found.commands,
                "desktop" => &mut found.desktop_files,
                "icon" => &mut found.icons,
                _ => return Err(malformed()),
            };
            list.push(path.to_owned());
        }
        Ok(found)
    }

    /// The bytes of one file, unless it has more than `limit`.
    pub fn read(&self, path: &str, limit: u32, progress: Progress) -> Result<Vec<u8>> {
        let text = self.script(READ, &[path, &limit.to_string()], progress)?;
        base64(text.trim_end()).ok_or_else(malformed)
    }
}

fn examination(list: &str) -> String {
    format!("files=$({list}) || exit\n{KINDS}")
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0_u32, 0);
    for character in text.trim_end_matches('=').bytes() {
        let value = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from(bits >> count & 0xff).ok()?);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    /// The script with a stand-in for the package manager, and real files of this machine.
    #[test]
    fn only_a_missing_list_is_a_failure() {
        let entries = |list: &str| {
            let script = examination(list);
            let done = Command::new("/bin/sh")
                .args(["-c", &script, "sh", "some-package"])
                .output()
                .unwrap();
            (done.status.code(), String::from_utf8(done.stdout).unwrap())
        };
        let found = "command /usr/bin/env\n".to_owned();
        for last in [
            "/usr/bin/scud-is-not-there",
            "/usr/share/doc",
            "/usr/bin/env",
        ] {
            let (code, output) = entries(&format!("printf '%s\\n' /. /usr/bin/env {last}"));
            assert_eq!(code, Some(0), "{last}");
            assert!(output.starts_with(&found), "{output}");
        }
        assert_eq!(
            entries("echo /usr/bin/env; exit 2"),
            (Some(2), String::new())
        );
        assert_eq!(entries("true"), (Some(0), String::new()));
        assert_eq!(
            entries("test \"$1\" = some-package && echo '(contains no files)'"),
            (Some(0), String::new())
        );
    }

    #[test]
    fn bytes_come_back_as_they_were() {
        for (text, bytes) in [
            ("", &b""[..]),
            ("aQ==", b"i"),
            ("iVBORw0KGgo=", b"\x89PNG\r\n\x1a\n"),
            ("/+7d", b"\xff\xee\xdd"),
        ] {
            assert_eq!(base64(text).as_deref(), Some(bytes), "{text}");
        }
        assert_eq!(base64("a b="), None);
    }
}
