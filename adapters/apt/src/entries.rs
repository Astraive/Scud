//! What the installed packages of a root offer to people, and which of them need each other.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{BackendFailure, EntryPoints, InstalledPackage};

use crate::root::{Progress, Root, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints what each installed package needs and provides.
const RELATIONS: &str = "dpkg-query --show --showformat \
    '${Package}\\t${db:Status-Status}\\t${Pre-Depends}, ${Depends}\\t${Provides}\\n'";

/// Prints every file of a package.
const FILES: &str = r#"dpkg-query --listfiles "$1""#;

impl Root<'_> {
    pub fn entries(&self, package: &InstalledPackage, progress: Progress) -> Result<EntryPoints> {
        self.0.entries(FILES, &package.name, progress)
    }

    pub fn dependents(&self, progress: Progress) -> Result<BTreeMap<String, Vec<String>>> {
        dependents(&self.script(RELATIONS, &[], progress)?)
    }
}

/// The names in one alternative of a relation, without versions and architectures.
fn name(relation: &str) -> &str {
    let relation = relation.trim();
    let end = relation.find([' ', '(', ':', '[']);
    &relation[..end.unwrap_or(relation.len())]
}

fn dependents(text: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut installed = Vec::new();
    // Every name that something installed answers to.
    let mut providers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for line in text.lines() {
        let [package, state, needs, provides] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        if ["config-files", "not-installed"].contains(&state) {
            continue;
        }
        installed.push((package, needs));
        let names = provides.split(',').map(name).chain([package]);
        for name in names.filter(|name| !name.is_empty()) {
            providers.entry(name).or_default().insert(package);
        }
    }
    if installed.is_empty() {
        return Err(unknown("incomplete-installed-database"));
    }
    let mut found: BTreeMap<String, BTreeSet<String>> = installed
        .iter()
        .map(|(package, _)| ((*package).to_owned(), BTreeSet::new()))
        .collect();
    for (package, needs) in &installed {
        for alternatives in needs.split(',').filter(|one| !one.trim().is_empty()) {
            let able: BTreeSet<_> = alternatives
                .split('|')
                .filter_map(|one| providers.get(name(one)))
                .flatten()
                .collect();
            // With several of them installed, it can do without each one. All of them are named,
            // because removing the others first would change that.
            for provider in able.into_iter().filter(|provider| *provider != package) {
                let own = found.entry((*provider).to_owned()).or_default();
                own.insert((*package).to_owned());
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|(name, own)| (name, own.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dependency_can_have_a_version_alternatives_or_another_name() {
        let text = "jq\tinstalled\t, libjq1 (= 1.7.1-3build1), libc6 (>= 2.38)\t\n\
            libjq1\tinstalled\t, libonig5 (>= 6.9.5), libc6:any\t\n\
            libonig5\tinstalled\tdpkg (>= 1.15), \t\n\
            libc6\tinstalled\t, \tlibc6-extra (= 2.39)\n\
            mail\tinstalled\t, exim4 | mail-transport-agent, absent | jq\t\n\
            postfix\tinstalled\t, \tmail-transport-agent\n\
            old\tconfig-files\t, libjq1\t\n";
        let found = dependents(text).unwrap();
        let of = |name: &str| found[name].iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(of("libjq1"), ["jq"]);
        assert_eq!(of("libonig5"), ["libjq1"]);
        assert_eq!(of("libc6"), ["jq", "libjq1"]);
        assert_eq!(of("jq"), ["mail"]);
        assert_eq!(of("postfix"), ["mail"], "it provides the name");
        assert_eq!(of("mail"), [""; 0]);
        assert!(!found.contains_key("old"));
        assert!(dependents("jq\tinstalled\n").is_err());
        assert!(dependents("").is_err());
    }
}
