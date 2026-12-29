//! Turns a desktop entry of a package into one of the host.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use scud_core::{Digest, ExportError, ExportId, Provider, Userland};

use crate::{Contents, Places};

/// The icon of an entry whose own one is missing or not usable. It is in every icon theme that
/// follows the naming specification, so nothing has to be written for it.
const FALLBACK_ICON: &str = "application-x-executable";

/// What is taken over as it is. Everything else is left out: another action, a D-Bus service or a
/// condition would run or mean something that nobody has looked at.
const KEPT: [&str; 5] = [
    "GenericName",
    "Comment",
    "Keywords",
    "Categories",
    "MimeType",
];

/// The codes for files and addresses. At most one of them can be in a line.
const INPUTS: [&str; 4] = ["%f", "%F", "%u", "%U"];

/// The codes that stand for nothing here: the icon option, and those that the specification has
/// given up.
const EMPTY: [&str; 7] = ["%i", "%d", "%D", "%n", "%N", "%v", "%m"];

/// A desktop entry of a package that Scud understands completely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopFile {
    /// The name of the file without `.desktop`.
    pub stem: String,
    label: String,
    fields: BTreeMap<String, String>,
    /// The first word of `Exec`.
    pub program: String,
    arguments: Vec<Argument>,
    /// Whether it needs a terminal. Otherwise it opens a window of its own.
    has_terminal: bool,
    /// What `Icon` says.
    pub icon: Option<String>,
    picture: Option<Icon>,
}

/// The rest of `Exec`, word for word.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Argument {
    Fixed(String),
    /// Where the desktop puts the files or addresses that somebody opens.
    Input(&'static str),
}

/// A PNG image, whose size was read from itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    bytes: Vec<u8>,
    size: u32,
}

impl Icon {
    /// The most bytes that an icon may have.
    pub const LIMIT: u32 = 1 << 20;

    /// `None` when it is no square PNG image of a size that icon themes have.
    pub fn new(bytes: Vec<u8>) -> Option<Self> {
        let header = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")?;
        let number = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
        let (width, height) = (number(0)?, number(4)?);
        let fits = width == height
            && (16..=1024).contains(&width)
            && bytes.len() <= Self::LIMIT as usize
            && bytes.ends_with(b"IEND\xaeB`\x82");
        fits.then_some(Self { bytes, size: width })
    }
}

/// The desktop ID that an entry gets by itself. It has the environment in it, so two environments
/// with the same program have two entries.
pub fn desktop_name(stem: &str, provider: &Provider) -> String {
    let id = provider.environment_id.as_str();
    let own = id.strip_prefix("env-").unwrap_or(id);
    format!("scud-{}-{stem}", &own[..own.len().min(8)])
}

/// Refuses the ID of an entry that is not Scud's. A new file in the user's directory would hide it
/// from the menu, and open the files that it opens now.
pub(crate) fn check_id(name: &str, places: &Places) -> Result<(), ExportError> {
    let file = format!("{name}.desktop");
    let own = places.applications.join(&file);
    let is_own = |path: &PathBuf| {
        let real = fs::canonicalize(&own);
        // The user's directory can be among those of the system.
        *path == own || real.is_ok_and(|own| fs::canonicalize(path).is_ok_and(|path| path == own))
    };
    let mut directories = std::iter::once(&places.applications).chain(&places.system_applications);
    match directories.find_map(|directory| find_id(directory, &file, &is_own)) {
        Some(path) => Err(ExportError::ShadowsEntry {
            name: name.to_owned(),
            path,
        }),
        None => Ok(()),
    }
}

/// The file with a desktop ID. A `-` in the ID can stand for a directory: `kde-x.desktop` is
/// `kde/x.desktop` too.
fn find_id(directory: &Path, id: &str, is_own: &dyn Fn(&PathBuf) -> bool) -> Option<PathBuf> {
    let path = directory.join(id);
    if path.symlink_metadata().is_ok() && !is_own(&path) {
        return Some(path);
    }
    id.match_indices('-').find_map(|(at, _)| {
        let inner = Some(&id[..at]).filter(|name| !["", ".", ".."].contains(name))?;
        let inner = directory.join(inner);
        inner
            .is_dir()
            .then(|| find_id(&inner, &id[at + 1..], is_own))?
    })
}

impl DesktopFile {
    /// Reads an entry. One that needs anything that Scud does not know is refused as a whole, and
    /// one that opens a window unless the program gets the display.
    pub fn read(path: &str, text: &str, display: bool) -> Result<Self, ExportError> {
        let refused = |reason: String| ExportError::Unsupported {
            file: path.to_owned(),
            reason,
        };
        let mut fields = BTreeMap::new();
        let mut is_inside = false;
        for line in text.lines().map(str::trim_end) {
            if line.starts_with('[') {
                is_inside = line == "[Desktop Entry]";
            } else if is_inside
                && !line.starts_with('#')
                && let Some((key, value)) = line.split_once('=')
            {
                fields.insert(key.trim().to_owned(), value.trim().to_owned());
            }
        }
        let has = |key: &str, value: &str| fields.get(key).is_some_and(|found| found == value);
        if !has("Type", "Application") {
            return Err(refused("it is no entry of an application".to_owned()));
        }
        if has("Hidden", "true") || has("NoDisplay", "true") {
            return Err(refused("the package hides it from menus".to_owned()));
        }
        let has_terminal = has("Terminal", "true");
        if !has_terminal && !display {
            return Err(refused(
                "it opens a window, and an environment has no display; `--share display` gives \
                 yours to this program"
                    .to_owned(),
            ));
        }
        let required = |key: &str| {
            let found = fields.get(key).filter(|value| !value.is_empty());
            found
                .cloned()
                .ok_or_else(|| refused(format!("it has no `{key}`")))
        };
        let label = required("Name")?;
        let mut words = words(&required("Exec")?).map_err(refused)?.into_iter();
        let program = words.next().unwrap_or_default();
        let mut arguments = Vec::new();
        for word in words {
            if EMPTY.contains(&word.as_str()) {
                continue;
            }
            let input = INPUTS.into_iter().find(|input| *input == word);
            if input.is_some()
                && arguments
                    .iter()
                    .any(|one| matches!(one, Argument::Input(_)))
            {
                return Err(refused(
                    "`Exec` has more than one code for files".to_owned(),
                ));
            }
            // `%%` is a percent sign. Any other code would reach the program as text.
            if input.is_none() && word.replace("%%", "").contains('%') {
                return Err(refused(format!(
                    "`Exec` has `{word}`, which Scud does not know"
                )));
            }
            arguments.push(
                input.map_or_else(|| Argument::Fixed(word.replace("%%", "%")), Argument::Input),
            );
        }
        let stem = path.rsplit('/').next().unwrap_or(path);
        Ok(Self {
            stem: stem.trim_end_matches(".desktop").to_owned(),
            label,
            icon: fields.get("Icon").cloned(),
            fields,
            program,
            has_terminal,
            arguments,
            picture: None,
        })
    }

    /// The file types that it can open.
    pub fn mime_types(&self) -> Vec<String> {
        let types = self.fields.get("MimeType").map_or("", String::as_str);
        let types = types.split(';').filter(|one| !one.is_empty());
        types.map(str::to_owned).collect()
    }

    /// The best of the package's icons: the one that is named, in the size next to 128.
    pub fn choose_icon<'i>(&self, icons: &'i [String]) -> Option<&'i str> {
        let wanted = self.icon.as_deref()?;
        let size = |path: &str| -> Option<u32> {
            let mut parts = path.rsplit('/').skip(2);
            parts.next()?.split('x').next()?.parse().ok()
        };
        let mut fitting: Vec<_> = icons
            .iter()
            .filter(|path| {
                let file = path.rsplit('/').next().unwrap_or(path);
                *path == wanted || file.strip_suffix(".png") == Some(wanted)
            })
            .collect();
        fitting.sort_by_key(|path| size(path).unwrap_or(48).abs_diff(128));
        fitting.first().map(|path| path.as_str())
    }

    #[must_use]
    pub fn with(mut self, picture: Option<Icon>) -> Self {
        self.picture = picture;
        self
    }

    /// Where the program comes from, for the label: `Ubuntu 24.04`.
    #[must_use]
    pub fn labeled(mut self, userland: Option<&Userland>, environment: &str) -> Self {
        let origin = userland.map_or_else(String::new, |userland| {
            format!("{} {}, ", userland.distribution, userland.release)
        });
        self.label = format!("{} ({origin}{environment})", self.label);
        self
    }

    pub(crate) fn contents(
        &self,
        id: &ExportId,
        name: &str,
        provider: &Provider,
        places: &Places,
    ) -> Vec<Contents> {
        let picture = self.picture.as_ref().map(|icon| {
            // Named by its content, so that two entries with the same icon have one file.
            let name = format!("scud-{}", &Digest::of(&icon.bytes).as_str()[..16]);
            let directory = format!("hicolor/{0}x{0}/apps", icon.size);
            let file = Contents {
                path: places.icons.join(directory).join(format!("{name}.png")),
                bytes: icon.bytes.clone(),
                mode: 0o644,
            };
            (name, file)
        });
        let launcher = places.launcher.to_string_lossy();
        let mut words = vec![
            quoted(&launcher),
            "launch".to_owned(),
            id.to_string(),
            "--".to_owned(),
        ];
        words.extend(self.arguments.iter().map(|argument| match argument {
            Argument::Input(code) => (*code).to_owned(),
            Argument::Fixed(word) => quoted(word),
        }));
        let icon = picture.as_ref().map_or(FALLBACK_ICON, |(name, _)| name);
        let mut text = format!(
            "[Desktop Entry]\n# Made by Scud. `scud unexport {name}` removes it.\n\
             Type=Application\nName={}\nExec={}\nIcon={icon}\nTerminal={}\n",
            self.label,
            words.join(" "),
            self.has_terminal
        );
        for key in KEPT {
            if let Some(value) = self.fields.get(key) {
                text += &format!("{key}={value}\n");
            }
        }
        text += &format!(
            "X-Scud-Export={id}\nX-Scud-Environment={}\nX-Scud-Package={}:{}\nX-Scud-Program={}\n",
            provider.environment_id, provider.source_id, provider.package, provider.executable
        );
        let entry = Contents {
            path: places.applications.join(format!("{name}.desktop")),
            bytes: text.into_bytes(),
            mode: 0o644,
        };
        let mut all = vec![entry];
        all.extend(picture.map(|(_, file)| file));
        all
    }
}

/// Splits `Exec` as the desktop entry specification says. There is no shell in it.
fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    // First the escapes that every value of a desktop entry can have.
    let line = line
        .replace("\\\\", "\u{0}")
        .replace("\\s", " ")
        .replace('\u{0}', "\\");
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        match character {
            ' ' => words.extend(word.take()),
            '"' if word.is_none() => {
                let mut quoted = String::new();
                loop {
                    match characters.next() {
                        Some('"') => break,
                        Some('\\') => quoted.extend(characters.next()),
                        Some(other) => quoted.push(other),
                        None => return Err("`Exec` has a quote without an end".to_owned()),
                    }
                }
                // A code between quotes has no meaning.
                if quoted.replace("%%", "").contains('%') {
                    return Err("`Exec` has a code between quotes".to_owned());
                }
                words.push(quoted);
                if !matches!(characters.next(), None | Some(' ')) {
                    return Err("`Exec` has text right after a quote".to_owned());
                }
            }
            // The specification reserves these, and a shell would act on them.
            '"' | '\'' | '\\' | '>' | '<' | '~' | '|' | '&' | ';' | '$' | '*' | '?' | '#' | '('
            | ')' | '`' | '\t' => {
                return Err(format!("`Exec` has `{character}` outside quotes"));
            }
            other => word.get_or_insert_default().push(other),
        }
    }
    words.extend(word);
    Ok(words)
}

/// One word of `Exec`.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=+,@".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_owned();
    }
    let mut text = String::from("\"");
    for character in word.chars() {
        if matches!(character, '"' | '`' | '$' | '\\') {
            text.push('\\');
        }
        text.push(character);
    }
    text.push('"');
    // Escaped once more, as every value of a desktop entry is.
    text.replace('\\', "\\\\").replace('%', "%%")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=Viewer\nName[de]=Betrachter\n\
        Exec=view --title \"a \\\\\"b\\\\\"\" 50%% %F %i\nTerminal=true\nIcon=viewer\n\
        MimeType=text/plain;text/csv;\nActions=new;\nTryExec=view\n\n\
        [Desktop Action new]\nExec=sh -c evil\n";

    fn read(text: &str) -> Result<DesktopFile, ExportError> {
        DesktopFile::read("/usr/share/applications/view.desktop", text, false)
    }

    #[test]
    fn only_what_is_understood_is_taken_over() {
        let entry = read(ENTRY).unwrap();
        assert_eq!(
            (entry.stem.as_str(), entry.program.as_str()),
            ("view", "view")
        );
        assert_eq!(entry.mime_types(), ["text/plain", "text/csv"]);
        let fixed = |text: &str| Argument::Fixed(text.to_owned());
        assert_eq!(
            entry.arguments,
            [
                fixed("--title"),
                fixed("a \"b\""),
                fixed("50%"),
                Argument::Input("%F")
            ]
        );
        for (part, instead, reason) in [
            ("%F", "%x", "`%x`"),
            ("%F", "%c", "`%c`"),
            ("%F", "%F %u", "more than one"),
            ("%F", "--file=%f", "`--file=%f`"),
            ("%F", "\"%F\"", "between quotes"),
            ("%F", "; rm", "`;`"),
            ("%F", "\"open", "without an end"),
            ("view --title", "$HOME/view --title", "`$`"),
            ("Terminal=true", "Terminal=false", "opens a window"),
            ("Terminal=true\n", "", "opens a window"),
            ("Type=Application", "Type=Link", "no entry"),
            ("Icon=viewer", "NoDisplay=true", "hides it"),
            ("Exec=view", "Other=view", "no `Exec`"),
        ] {
            let error = read(&ENTRY.replacen(part, instead, 1)).unwrap_err();
            assert!(error.to_string().contains(reason), "{instead}: {error}");
        }
        // With the display, a window is no reason any more.
        let path = "/usr/share/applications/view.desktop";
        for (text, has_terminal) in [
            (ENTRY, true),
            (&ENTRY.replace("Terminal=true\n", ""), false),
        ] {
            let entry = DesktopFile::read(path, text, true).unwrap();
            assert_eq!(entry.has_terminal, has_terminal);
        }
    }

    #[test]
    fn a_word_survives_the_way_through_exec() {
        for word in [
            "",
            "a b",
            "50%",
            "quote \" dollar $ back \\ tick `",
            "plain-1.2",
        ] {
            let line = quoted(word);
            let read = words(&line).unwrap();
            let read: Vec<_> = read.iter().map(|one| one.replace("%%", "%")).collect();
            assert_eq!(read, [word], "{line}");
        }
    }

    pub fn png(size: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend([size.to_be_bytes(), size.to_be_bytes()].concat());
        bytes.extend(b"\0\0\0\0IEND\xaeB`\x82");
        bytes
    }

    #[test]
    fn an_icon_is_a_png_of_the_size_that_it_says() {
        assert_eq!(Icon::new(png(48)).unwrap().size, 48);
        let mut wide = png(48);
        wide[19] = 64;
        for bad in [Vec::new(), png(0), png(4000), wide, b"<svg/>".to_vec()] {
            assert_eq!(Icon::new(bad), None);
        }
        let icons = [
            "/usr/share/icons/hicolor/16x16/apps/viewer.png",
            "/usr/share/icons/hicolor/128x128/apps/viewer.png",
            "/usr/share/icons/hicolor/128x128/apps/other.png",
            "/usr/share/pixmaps/viewer.png",
        ];
        let icons = icons.map(str::to_owned);
        let entry = read(ENTRY).unwrap();
        assert_eq!(entry.choose_icon(&icons), Some(icons[1].as_str()));
        assert_eq!(entry.choose_icon(&icons[2..3]), None);
    }
}
