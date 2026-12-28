//! What an environment can reach of the machine and of the user's session.
//!
//! `docs/decisions/scud-grant-001.md` describes each resource. An environment gets nothing by
//! itself, and a request that cannot be met is refused. It never becomes a wider one.

use std::{fmt, path::Path, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::EnvironmentError;

/// One kind of thing that a container can share with the machine around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Resource {
    Home,
    Project,
    Display,
    Sound,
    Network,
    Devices,
}

const RESOURCES: [Resource; 6] = [
    Resource::Home,
    Resource::Project,
    Resource::Display,
    Resource::Sound,
    Resource::Network,
    Resource::Devices,
];

impl fmt::Display for Resource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Home => "home",
            Self::Project => "project",
            Self::Display => "display",
            Self::Sound => "sound",
            Self::Network => "network",
            Self::Devices => "devices",
        })
    }
}

/// Something that somebody asks to share, as in `project=/home/me/app`, `project:ro=/home/me/app`
/// or `display`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRequest {
    pub resource: Resource,
    /// The directory of a project.
    pub path: Option<String>,
    pub read_only: bool,
}

impl FromStr for ShareRequest {
    type Err = EnvironmentError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (kind, path) = match text.split_once('=') {
            Some((kind, path)) => (kind, Some(path.to_owned())),
            None => (text, None),
        };
        let (kind, read_only) = match kind.strip_suffix(":ro") {
            Some(kind) => (kind, true),
            None => (kind, false),
        };
        let resource = RESOURCES
            .into_iter()
            .find(|resource| resource.to_string() == kind)
            .ok_or_else(|| {
                let known = RESOURCES.map(|resource| resource.to_string()).join(", ");
                refused(format!("`{kind}` is not one of {known}"))
            })?;
        let is_project = resource == Resource::Project;
        if is_project != path.is_some() || (read_only && !is_project) {
            return Err(refused(format!(
                "`{text}` is not understood; a project is `project=<directory>` or \
                 `project:ro=<directory>`, and everything else is only its name"
            )));
        }
        Ok(Self {
            resource,
            path,
            read_only,
        })
    }
}

/// A directory of the user that an environment sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Share {
    /// On the machine, without symbolic links.
    pub source: String,
    /// In the environment.
    pub target: String,
    pub read_only: bool,
}

impl Share {
    /// Where a directory of the machine is in the environment. `None` when this does not share it.
    pub fn inside(&self, directory: &Path) -> Option<String> {
        let rest = directory.strip_prefix(&self.source).ok()?.to_str()?;
        Some(match rest {
            "" => self.target.clone(),
            rest => format!("{}/{rest}", self.target),
        })
    }

    /// Refuses a directory inside of another shared one, in whatever environment, and the other
    /// way round. A program that can write in the outer one could put a symbolic link in the place
    /// of the inner one. Two environments may share the same directory, because neither can
    /// replace it.
    pub fn apart<'s>(&self, mut others: impl Iterator<Item = &'s Self>) -> Result<(), String> {
        let source = Path::new(&self.source);
        let nested = |other: &Path| source.starts_with(other) || other.starts_with(source);
        let other =
            others.find(|other| other.source != self.source && nested(Path::new(&other.source)));
        match other {
            None => Ok(()),
            Some(other) => Err(format!(
                "{} and {}, which an environment has or would get, are one inside the other, and \
                 a program in the outer one could exchange the inner one",
                self.source, other.source
            )),
        }
    }
}

/// One row of what an environment can reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Access {
    pub resource: Resource,
    /// Whether this is more than every environment has.
    pub added: bool,
    pub effective: String,
    /// What to do instead when that is not enough. `None` where Scud can add access.
    pub alternative: Option<String>,
}

impl Resource {
    /// What every environment has.
    fn own(self) -> &'static str {
        match self {
            Self::Home => "a volume of its own at /home, and nothing of yours",
            Self::Project => "none of your directories",
            Self::Display => {
                "no display, so no window and no picture of the screen; only a program that is \
                 exported with it has yours while it runs"
            }
            Self::Sound => "neither sound nor microphone",
            Self::Network => {
                "a network of its own that leads to the Internet and to your local network; nothing \
                 reaches it from outside"
            }
            Self::Devices => "no device, only the likes of /dev/null",
        }
    }

    /// Why Scud does not share it, and what to do instead.
    pub fn alternative(self) -> Option<&'static str> {
        match self {
            Self::Project => None,
            Self::Home => Some("your home has keys and passwords; share the project's directory"),
            Self::Display => {
                Some("export the one program that needs it with `scud export --share display`")
            }
            Self::Sound => Some("a program with sound has to be installed on the host"),
            Self::Network => Some("a service that others have to reach belongs on the host"),
            Self::Devices => Some("a program that needs a device has to be installed on the host"),
        }
    }
}

/// Everything that an environment with these shares can reach, one row for each kind and one for
/// each project.
pub fn access(shares: &[Share]) -> Vec<Access> {
    let mut rows = Vec::new();
    for resource in RESOURCES {
        if resource == Resource::Project && !shares.is_empty() {
            rows.extend(shares.iter().map(|share| Access {
                resource,
                added: true,
                effective: format!(
                    "{} {} as {}",
                    if share.read_only {
                        "reads"
                    } else {
                        "reads, changes and deletes"
                    },
                    share.source,
                    share.target
                ),
                alternative: None,
            }));
            continue;
        }
        rows.push(Access {
            resource,
            added: false,
            effective: resource.own().to_owned(),
            alternative: resource.alternative().map(str::to_owned),
        });
    }
    rows
}

fn refused(problem: String) -> EnvironmentError {
    EnvironmentError::ShareRefused(vec![problem])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_adds_one_row_and_changes_no_other() {
        let share = Share {
            source: "/home/alice/app".to_owned(),
            target: "/projects/app".to_owned(),
            read_only: true,
        };
        let (private, shared) = (access(&[]), access(&[share]));
        assert_eq!(private.len(), 6);
        assert!(private.iter().all(|row| !row.added));
        for (before, after) in private.iter().zip(&shared) {
            if after.resource == Resource::Project {
                assert_eq!(after.effective, "reads /home/alice/app as /projects/app");
                assert!(after.added);
            } else {
                assert_eq!(before, after);
            }
        }
    }

    #[test]
    fn a_request_names_one_known_resource() {
        let request: ShareRequest = "project:ro=/a=b".parse().unwrap();
        assert_eq!(
            (request.path.as_deref(), request.read_only),
            (Some("/a=b"), true)
        );
        assert_eq!(
            "display".parse::<ShareRequest>().unwrap().resource,
            Resource::Display
        );
        for bad in [
            "",
            "gpu",
            "project",
            "home=/home/alice",
            "display:ro",
            "Project=/a",
        ] {
            assert!(bad.parse::<ShareRequest>().is_err(), "{bad}");
        }
    }
}
