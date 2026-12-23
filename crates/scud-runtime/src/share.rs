use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use scud_core::{EnvironmentError, Share, ShareRequest};

use crate::Result;

/// Where the projects are in every root.
pub(crate) const PROJECTS: &str = "/projects/";

/// Whose directories may be shared.
#[derive(Debug, Clone)]
pub struct Sharing {
    pub uid: u32,
    /// The home that the machine has for the user, and the one that the shell names. They can be
    /// different, and neither may be shared.
    pub homes: Vec<PathBuf>,
    /// Scud's own records. A program that could change them would decide what Scud does next.
    pub records: PathBuf,
    /// Where the session keeps its sockets.
    pub session: Option<PathBuf>,
    /// What environments have already.
    pub taken: Vec<Share>,
}

/// What the running system makes. `/run` has the sockets of every session.
const SYSTEM: [&str; 4] = ["/run", "/proc", "/sys", "/dev"];

impl Sharing {
    /// The least that meets the requests, or every reason why one of them cannot be met. Nothing
    /// is ever shared in the place of something else.
    pub fn grant(&self, requests: &[ShareRequest]) -> Result<Vec<Share>> {
        let (mut shares, mut problems) = (Vec::<Share>::new(), Vec::new());
        for request in requests {
            let path = match (&request.path, request.resource.alternative()) {
                (Some(path), None) => path,
                (_, alternative) => {
                    problems.push(format!(
                        "Scud cannot share {} with an environment: {}",
                        request.resource,
                        alternative.unwrap_or("it is not a directory")
                    ));
                    continue;
                }
            };
            let share = self.project(Path::new(path), request.read_only);
            let share = share.and_then(|share| {
                apart(&share, self.taken.iter().chain(&shares))?;
                Ok(share)
            });
            match share {
                Ok(share) if shares.iter().any(|one| one.target == share.target) => {
                    problems.push(format!("two projects would be at {}", share.target));
                }
                Ok(share) => shares.push(share),
                Err(problem) => problems.push(problem),
            }
        }
        match problems.is_empty() {
            true => Ok(shares),
            false => Err(EnvironmentError::ShareRefused(problems)),
        }
    }

    /// Whether everything that was shared before can be shared in the same way again.
    pub fn renew(&self, shares: &[Share]) -> Result<()> {
        let problems: Vec<_> = shares
            .iter()
            .filter_map(|share| {
                let now = self.project(Path::new(&share.source), share.read_only);
                match now {
                    Ok(now) if now == *share => apart(share, self.taken.iter().chain(shares)).err(),
                    Ok(now) => Some(format!("{} leads to {} by now", share.source, now.source)),
                    Err(problem) => Some(problem),
                }
            })
            .collect();
        match problems.is_empty() {
            true => Ok(()),
            false => Err(EnvironmentError::ShareRefused(problems)),
        }
    }

    fn project(&self, asked: &Path, read_only: bool) -> std::result::Result<Share, String> {
        let shown = asked.display();
        if !asked.is_absolute() {
            return Err(format!("{shown} is not a complete path"));
        }
        // What a symbolic link leads to is what the environment would get.
        let path = fs::canonicalize(asked).map_err(|error| format!("{shown}: {}", error.kind()))?;
        let about = fs::metadata(&path).map_err(|error| format!("{shown}: {}", error.kind()))?;
        let shown = path.display();
        if !about.is_dir() {
            return Err(format!("{shown} is not a directory"));
        }
        if about.uid() != self.uid {
            return Err(format!("{shown} is not yours"));
        }
        let session = self.session.iter();
        let session = session.map(|place| canonical(place));
        for place in SYSTEM.map(PathBuf::from).into_iter().chain(session) {
            if overlap(&place, &path) {
                return Err(format!(
                    "{shown} has or is a part of {}, where sockets lead to your display, your \
                     sound and programs of the host",
                    place.display()
                ));
            }
        }
        for home in self.homes.iter().map(|home| canonical(home)) {
            if home.starts_with(&path) {
                return Err(format!(
                    "{shown} has your whole home, with its keys and passwords; share the project's \
                     directory"
                ));
            }
            let first = path.strip_prefix(&home).ok();
            let first = first.and_then(|rest| rest.components().next());
            if first.is_some_and(|name| name.as_os_str().as_encoded_bytes().starts_with(b".")) {
                return Err(format!(
                    "{shown} is in a hidden directory of your home, where programs keep keys and \
                     settings"
                ));
            }
        }
        if overlap(&canonical(&self.records), &path) {
            return Err(format!("{shown} has Scud's own records"));
        }
        let mounts = fs::read_to_string("/proc/self/mountinfo")
            .map_err(|error| format!("/proc/self/mountinfo: {}", error.kind()))?;
        let mounts = mounts_below(&mounts, &path);
        if !mounts.is_empty() {
            return Err(format!(
                "{shown} has something else mounted in it, at {}; share that directory on its own \
                 or unmount it",
                mounts.join(", ")
            ));
        }
        let name = path.file_name().and_then(|name| name.to_str());
        let plain = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
        let name = name.filter(|name| name.chars().all(plain));
        let source = path
            .to_str()
            .filter(|path| !path.contains([',', '"', '\n']));
        match (name, source) {
            (Some(name), Some(source)) => Ok(Share {
                source: source.to_owned(),
                target: format!("{PROJECTS}{name}"),
                read_only,
            }),
            _ => Err(format!(
                "{shown} has characters that a mount cannot have; rename the directory"
            )),
        }
    }
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn overlap(one: &Path, other: &Path) -> bool {
    one.starts_with(other) || other.starts_with(one)
}

/// Refuses a directory inside of another shared one, in whatever environment, and the other way
/// round. A program that can write in the outer one could put a symbolic link in the place of the
/// inner one. Two environments may share the same directory, because neither can replace it.
fn apart<'s>(
    share: &Share,
    mut others: impl Iterator<Item = &'s Share>,
) -> std::result::Result<(), String> {
    let path = |share: &Share| PathBuf::from(&share.source);
    let other =
        others.find(|other| other.source != share.source && overlap(&path(share), &path(other)));
    match other {
        None => Ok(()),
        Some(other) => Err(format!(
            "{} and {}, which an environment has or would get, are one inside the other, and a \
             program in the outer one could exchange the inner one",
            share.source, other.source
        )),
    }
}

/// The places below a directory where something is mounted. The kernel writes a space and a few
/// other characters as a backslash and three digits.
fn mounts_below(mountinfo: &str, directory: &Path) -> Vec<String> {
    let places = mountinfo.lines().filter_map(|line| line.split(' ').nth(4));
    places
        .map(|place| {
            [
                ("\\040", " "),
                ("\\011", "\t"),
                ("\\012", "\n"),
                ("\\134", "\\"),
            ]
            .into_iter()
            .fold(place.to_owned(), |place, (code, character)| {
                place.replace(code, character)
            })
        })
        .filter(|place| Path::new(place) != directory && Path::new(place).starts_with(directory))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;

    struct Lab {
        directory: TempDir,
        sharing: Sharing,
    }

    impl Lab {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(directory.path()).unwrap();
            for name in [
                "home/code/app",
                "home/.ssh/app",
                "home/data/scud",
                "home/code/app/part",
                "listed/.config/app",
                "session/bus",
                "other/app",
            ] {
                fs::create_dir_all(root.join(name)).unwrap();
            }
            fs::write(root.join("home/file"), "").unwrap();
            let sharing = Sharing {
                uid: fs::metadata(&root).unwrap().uid(),
                homes: vec![root.join("listed"), root.join("home")],
                records: root.join("home/data/scud"),
                session: Some(root.join("session")),
                taken: Vec::new(),
            };
            Self { directory, sharing }
        }

        fn path(&self, name: &str) -> PathBuf {
            fs::canonicalize(self.directory.path()).unwrap().join(name)
        }

        fn grant(&self, names: &[&str]) -> std::result::Result<Vec<Share>, Vec<String>> {
            let requests: Vec<_> = names
                .iter()
                .map(|name| match name.contains('=') {
                    true => name.replace('=', &format!("={}/", self.path("").display())),
                    false => (*name).to_owned(),
                })
                .map(|text| text.trim_end_matches('/').parse().unwrap())
                .collect();
            self.sharing.grant(&requests).map_err(|error| match error {
                EnvironmentError::ShareRefused(problems) => problems,
                other => panic!("{other}"),
            })
        }
    }

    #[test]
    fn only_the_named_project_is_shared() {
        let lab = Lab::new();
        assert_eq!(lab.grant(&[]), Ok(Vec::new()));
        let [share] = &lab.grant(&["project:ro=home/code/app"]).unwrap()[..] else {
            panic!()
        };
        assert_eq!(share.source, lab.path("home/code/app").to_str().unwrap());
        assert_eq!(
            (share.target.as_str(), share.read_only),
            ("/projects/app", true)
        );
        assert_eq!(lab.sharing.renew(std::slice::from_ref(share)), Ok(()));
        // The directory became a way to somewhere else.
        fs::remove_dir_all(&share.source).unwrap();
        assert!(lab.sharing.renew(std::slice::from_ref(share)).is_err());
        symlink(lab.path("other/app"), &share.source).unwrap();
        assert!(lab.sharing.renew(std::slice::from_ref(share)).is_err());
    }

    #[test]
    fn what_cannot_be_shared_is_refused_and_nothing_else_is_shared() {
        let lab = Lab::new();
        symlink(lab.path("home"), lab.path("other/link")).unwrap();
        symlink(lab.path("home/.ssh/app"), lab.path("home/code/keys")).unwrap();
        for refused in [
            "project=home/code/missing",
            "project=home",
            "project=",
            "project=home/file",
            "project=home/.ssh/app",
            "project=home/data",
            "project=home/data/scud",
            "project=other/link",
            "project=home/code/keys",
            "project=listed",
            "project=listed/.config/app",
            "project=session",
            "project=session/bus",
            "home",
            "display",
            "sound",
            "network",
            "devices",
        ] {
            let problems = lab.grant(&["project=home/code/app", refused]).unwrap_err();
            assert_eq!(problems.len(), 1, "{refused}: {problems:?}");
        }
        assert!(
            lab.grant(&["project=home/code/app", "project=other/app"])
                .is_err()
        );
        let stranger = Sharing {
            uid: lab.sharing.uid + 1,
            ..lab.sharing.clone()
        };
        let request = format!("project={}", lab.path("home/code/app").display());
        assert!(stranger.grant(&[request.parse().unwrap()]).is_err());
    }

    #[test]
    fn nothing_of_the_running_system_is_a_project() {
        // They belong to root here, so only the owner is made to fit.
        for place in ["/run", "/proc/self", "/sys/kernel", "/dev", "/"] {
            let sharing = Sharing {
                uid: fs::metadata(place).unwrap().uid(),
                homes: Vec::new(),
                records: "/nowhere".into(),
                session: None,
                taken: Vec::new(),
            };
            let refused = sharing.project(Path::new(place), true).unwrap_err();
            assert!(refused.contains("sockets"), "{place}: {refused}");
        }
    }

    #[test]
    fn a_directory_inside_of_another_shared_one_is_refused() {
        let mut lab = Lab::new();
        let [outer, inner] = ["project:ro=home/code", "project=home/code/app"];
        for both in [[outer, inner], [inner, outer]] {
            let problems = lab.grant(&both).unwrap_err();
            assert!(problems[0].contains("one inside the other"), "{problems:?}");
        }
        // Also when another environment has the other one.
        for (taken, asked) in [(outer, inner), (inner, outer)] {
            lab.sharing.taken = Vec::new();
            let own = lab.grant(&[asked]).unwrap();
            assert_eq!(lab.sharing.renew(&own), Ok(()));
            lab.sharing.taken = lab.grant(&[taken]).unwrap();
            assert!(lab.grant(&[asked]).is_err());
            assert!(lab.sharing.renew(&own).is_err());
            assert_eq!(lab.grant(&[taken]).as_ref(), Ok(&lab.sharing.taken));
        }
    }

    #[test]
    fn a_mount_in_a_project_is_named() {
        let line = |place: &str| format!("36 35 0:31 / {place} rw - tmpfs tmpfs rw\n");
        let text: String = ["/a", "/a/b", "/a/b/my\\040disk", "/a/bc"]
            .map(line)
            .concat();
        assert_eq!(mounts_below(&text, Path::new("/a/b")), ["/a/b/my disk"]);
        assert_eq!(mounts_below(&text, Path::new("/a/b/c")), [""; 0]);
    }
}
