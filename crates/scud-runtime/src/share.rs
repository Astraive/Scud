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
    pub home: Option<PathBuf>,
    /// Scud's own records. A program that could change them would decide what Scud does next.
    pub records: PathBuf,
}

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
            match self.project(Path::new(path), request.read_only) {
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
                    Ok(now) if now == *share => None,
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
        let home = self.home.as_ref();
        if let Some(home) = home.and_then(|home| fs::canonicalize(home).ok()) {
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
        let records = fs::canonicalize(&self.records).unwrap_or_else(|_| self.records.clone());
        if records.starts_with(&path) || path.starts_with(&records) {
            return Err(format!("{shown} has Scud's own records"));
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
                "other/app",
            ] {
                fs::create_dir_all(root.join(name)).unwrap();
            }
            fs::write(root.join("home/file"), "").unwrap();
            let sharing = Sharing {
                uid: fs::metadata(&root).unwrap().uid(),
                home: Some(root.join("home")),
                records: root.join("home/data/scud"),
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
        fs::remove_dir(&share.source).unwrap();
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
}
