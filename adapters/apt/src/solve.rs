//! What APT's own solver says about a change, without making it.

use scud_core::{BackendFailure, Blocker, BlockerCode};

use crate::root::{Progress, Root, WHOLE_LIST, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Options for every simulation and every change. They only take away what a root's own
/// configuration may allow: packages without a signed release, a change that nobody asked for,
/// questions, and waiting for a lock.
pub const OPTIONS: [&str; 17] = [
    "-q",
    "-o",
    "APT::Get::AllowUnauthenticated=false",
    "-o",
    "APT::Get::AutomaticRemove=false",
    "-o",
    "APT::Get::allow-change-held-packages=false",
    "-o",
    "APT::Get::allow-remove-essential=false",
    "-o",
    "DPkg::Lock::Timeout=0",
    "-o",
    "DPkg::Use-Pty=false",
    "-o",
    "APT::Get::Purge=false",
    "-o",
    "Acquire::AllowInsecureRepositories=false",
];

/// A package that would be unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub name: String,
    pub before: Option<String>,
    pub after: String,
    /// The first release that has it, in APT's words.
    pub origin: String,
    pub arch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmet {
    pub package: String,
    /// APT's own words, such as `Depends: libjq1 (= 1.7) but 1.8 is to be installed`.
    pub relation: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Simulation {
    pub selected: Vec<Selected>,
    /// The names and versions of the packages that would go.
    pub removed: Vec<(String, String)>,
    /// Packages on hold that would change anyway.
    pub held: Vec<String>,
    pub kept_back: Vec<String>,
    /// Which packages would lack what, if APT found no solution. `None` when it did.
    pub refusal: Option<Vec<Unmet>>,
}

impl Root<'_> {
    /// Lets APT solve a request. Its simulation takes no lock and changes nothing.
    pub fn simulate(&self, request: &[&str], progress: Progress) -> Result<Simulation> {
        let script = format!("{WHOLE_LIST}\nwith_whole_list \"$@\"");
        let words = [
            "/usr/bin/sh",
            "-c",
            &script,
            "sh",
            "/usr/bin/apt-get",
            "--simulate",
        ];
        let words = words.into_iter().chain(OPTIONS);
        let done = self.execute(words.chain(request.iter().copied()), progress)?;
        let simulation = parse(&done.stdout, &done.stderr, done.code)?;
        if simulation.refusal.as_ref().is_some_and(Vec::is_empty) {
            for line in done.stderr.lines() {
                progress(&format!("apt: {line}"));
            }
            return Err(unknown("apt-error"));
        }
        Ok(simulation)
    }

    pub fn holds(&self, progress: Progress) -> Result<Vec<String>> {
        let held = self.script("apt-mark showhold", &[], progress)?;
        Ok(held.lines().map(str::to_owned).collect())
    }
}

impl Simulation {
    /// Everything that keeps the request from being carried out as APT solved it. `holds` are all
    /// packages that somebody put on hold.
    pub fn blockers(&self, holds: &[String]) -> Vec<Blocker> {
        let blocker = |code, message| Blocker { code, message };
        let mut blockers = Vec::new();
        for name in &self.held {
            blockers.push(blocker(
                BlockerCode::Held,
                format!("{name} is on hold; `apt-mark unhold {name}` in the environment ends that"),
            ));
        }
        for unmet in self.refusal.iter().flatten() {
            let line = format!("{}: {}", unmet.package, unmet.relation);
            // APT speaks of held packages whenever it finds no solution. Only a real hold counts.
            let held = holds.iter().find(|name| {
                line.split(|c: char| c.is_whitespace() || "(),|".contains(c))
                    .any(|word| word == **name)
            });
            blockers.push(match held {
                Some(name) => blocker(BlockerCode::Held, format!("{line} ({name} is on hold)")),
                None => blocker(BlockerCode::UnsatisfiedDependency, line),
            });
        }
        blockers
    }
}

fn parse(stdout: &str, stderr: &str, code: i32) -> Result<Simulation> {
    let mut simulation = Simulation::default();
    let mut unmet = Vec::new();
    let mut heading = "";
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("Inst ") {
            simulation
                .selected
                .push(selected(rest).ok_or_else(malformed)?);
        } else if let Some(rest) = line.strip_prefix("Remv ") {
            simulation
                .removed
                .push(removed(rest).ok_or_else(malformed)?);
        } else if line.starts_with(' ') {
            let names = line.split_whitespace().map(str::to_owned);
            match heading {
                "The following held packages will be changed:" => simulation.held.extend(names),
                "The following packages have been kept back:"
                | "The following upgrades have been deferred due to phasing:" => {
                    simulation.kept_back.extend(names);
                }
                "The following packages have unmet dependencies:" => unmet.push(line.trim()),
                _ => {}
            }
        } else {
            heading = line;
        }
    }
    if code != 0 {
        let is_unsolvable = [
            "Unable to correct problems",
            "pkgProblemResolver::Resolve generated breaks",
            "Unmet dependencies",
            // APT 3.1 and later.
            "Unable to satisfy dependencies",
        ]
        .iter()
        .any(|reason| stderr.contains(reason));
        // An empty reason is an error that Scud does not understand.
        simulation.refusal = Some(if is_unsolvable {
            relations(&unmet)
        } else {
            stderr.lines().filter_map(unavailable).collect()
        });
        simulation.selected.clear();
        simulation.removed.clear();
    }
    Ok(simulation)
}

/// `E: The package jq needs to be reinstalled, but I can't find an archive for it.`
fn unavailable(line: &str) -> Option<Unmet> {
    let (package, _) = line
        .strip_prefix("E: The package ")?
        .split_once(" needs to be reinstalled, but I can't find an archive for it")?;
    Some(Unmet {
        package: package.to_owned(),
        relation: "it has to be installed again, and no package list has this version".to_owned(),
    })
}

/// `jq : Depends: libjq1 (= 1.7) but 1.8 is to be installed`. More lines about the same package
/// leave its name out.
fn relations(lines: &[&str]) -> Vec<Unmet> {
    let mut package = "";
    let mut found = Vec::new();
    for line in lines {
        let relation = match line.split_once(" : ") {
            Some((name, relation)) => {
                package = name.trim();
                relation
            }
            None => line,
        };
        // A recommendation is no reason.
        if !relation.starts_with("Recommends") && !relation.starts_with("Suggests") {
            found.push(Unmet {
                package: package.to_owned(),
                relation: relation.to_owned(),
            });
        }
    }
    found
}

/// `libjq1 [1.7-1] (1.7.1-3 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble [amd64])`, where the
/// installed version is only there for an upgrade. Kali only has the name of the suite there. More brackets with other packages can follow.
fn selected(text: &str) -> Option<Selected> {
    let (name, rest) = text.split_once(' ')?;
    let (before, rest) = match rest.strip_prefix('[') {
        Some(rest) => {
            let (version, rest) = rest.split_once("] ")?;
            (Some(version.to_owned()), rest)
        }
        None => (None, rest),
    };
    let (inside, _) = rest.strip_prefix('(')?.split_once("])")?;
    let (origins, arch) = inside.rsplit_once(" [")?;
    let (after, origins) = origins.split_once(' ')?;
    let origin = origins.split(", ").next()?;
    // A name with an architecture is not one of the root's own.
    (!name.contains(':')).then(|| Selected {
        name: name.to_owned(),
        before,
        after: after.to_owned(),
        origin: origin.to_owned(),
        arch: arch.to_owned(),
    })
}

fn removed(text: &str) -> Option<(String, String)> {
    let (name, rest) = text.split_once(" [")?;
    let (version, _) = rest.split_once(']')?;
    (!name.contains(':')).then(|| (name.to_owned(), version.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_selected_package_is_understood_or_nothing_is() {
        let text = "Reading package lists...\nThe following packages have been kept back:\n  a b\n\
            Inst libonig5 (6.9.9-1build1 Ubuntu:24.04/noble [amd64])\n\
            Inst libjq1 [1.7.1-3build1] (1.7.1-3ubuntu0.24.04.4 Ubuntu:24.04/noble-updates, \
            Ubuntu:24.04/noble-security [amd64]) [jq:amd64 ]\nRemv old [1:2.0-1]\n\
            Conf libonig5 (6.9.9-1build1 Ubuntu:24.04/noble [amd64])\n";
        let found = parse(text, "", 0).unwrap();
        assert_eq!(found.kept_back, ["a", "b"]);
        assert_eq!(found.removed, [("old".to_owned(), "1:2.0-1".to_owned())]);
        let [first, second] = &found.selected[..] else {
            panic!("{found:?}")
        };
        assert_eq!(
            (first.origin.as_str(), &first.before),
            ("Ubuntu:24.04/noble", &None)
        );
        assert_eq!(second.origin, "Ubuntu:24.04/noble-updates");
        assert_eq!(second.before.as_deref(), Some("1.7.1-3build1"));
        for bad in [
            "Inst jq",
            "Inst jq (1.7)",
            "Inst jq:i386 (1 U/noble [i386])",
            "Remv jq",
        ] {
            assert_eq!(parse(bad, "", 0), Err(malformed()), "{bad}");
        }
    }

    #[test]
    fn a_hold_is_named_only_where_there_is_one() {
        let text = "The following packages have unmet dependencies:\n \
            jq : Depends: libjq1 (= 1.7.1-3build1) but 1.7.1-3ubuntu0.24.04.4 is to be installed\n";
        let error = "E: Unable to correct problems, you have held broken packages.\n";
        let found = parse(text, error, 100).unwrap();
        let codes = |holds: &[String]| -> Vec<_> {
            found
                .blockers(holds)
                .into_iter()
                .map(|one| one.code)
                .collect()
        };
        assert_eq!(codes(&[]), [BlockerCode::UnsatisfiedDependency]);
        assert_eq!(codes(&["libjq1".to_owned()]), [BlockerCode::Held]);
        assert_eq!(
            codes(&["jq1".to_owned()]),
            [BlockerCode::UnsatisfiedDependency]
        );
        let error =
            "E: The package jq needs to be reinstalled, but I can't find an archive for it.\n";
        let refusal = parse("", error, 100).unwrap().refusal.unwrap();
        assert_eq!(refusal[0].package, "jq");
        // Any other error is not a reason that Scud could explain.
        let other = parse("", "E: Something else\n", 100).unwrap();
        assert_eq!(other.refusal, Some(Vec::new()));
    }
}
