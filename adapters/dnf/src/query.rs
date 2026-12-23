//! What the package lists of a root offer.

use std::collections::BTreeMap;

use scud_core::{
    BackendFailure, Lookup, PackageCandidate, PackageDetail, PackageRequest, Relation, SourceId,
};
use scud_runtime::dnf::version;

use crate::root::{Index, Progress, Root, malformed};

type Result<T> = std::result::Result<T, BackendFailure>;

const FIELDS: &str = "--queryformat=%{name}\\t%{epoch}:%{version}-%{release}\\t%{arch}\\t%{repoid}\\t\
    %{downloadsize}\\t%{installsize}\\t%{license}\\t%{url}\\t%{summary}\\n";

/// The most names in one question, because a command line has a limit.
const CHUNK: usize = 1000;

/// One version in one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Offer {
    detail: PackageDetail,
    /// With its epoch, also if that is 0.
    complete: String,
}

impl Root<'_> {
    /// Finds the packages with exactly the requested name, or those that a search finds.
    pub fn lookup(
        &self,
        request: &PackageRequest,
        only_name: bool,
        indexes: &[Index],
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        let source: SourceId = self.record.distribution.clone();
        for problem in indexes.iter().filter_map(|index| index.problem.as_ref()) {
            progress(problem);
        }
        let wanted = |repository: &str| {
            let asked = request.repository.as_ref();
            asked.is_none_or(|asked| asked.as_str() == repository)
        };
        let asked: Vec<_> = indexes
            .iter()
            .filter(|index| wanted(&index.repository))
            .collect();
        if asked.iter().all(|index| index.digest.is_none()) && !asked.is_empty() {
            progress(
                "This environment has no package lists yet. `scud sources refresh` gets them.",
            );
            return Err(BackendFailure::Unavailable);
        }
        let names = if only_name {
            vec![request.name.to_string()]
        } else {
            let found = self.ask(&["search", request.name.as_str()], progress)?;
            // ` jq.x86_64<tab>Command-line JSON processor` below lines that say what matched.
            let mut names: Vec<_> = found
                .lines()
                .filter_map(|line| line.strip_prefix(' ')?.split_once('\t'))
                .filter_map(|(package, _)| Some(package.rsplit_once('.')?.0.to_owned()))
                .collect();
            names.sort();
            names.dedup();
            names
        };
        let mut by_name: BTreeMap<String, Vec<Offer>> = BTreeMap::new();
        for some in names.chunks(CHUNK) {
            let mut words = vec!["repoquery", FIELDS];
            words.extend(some.iter().map(String::as_str));
            for line in self.ask(&words, progress)?.lines() {
                let offer = offer(line, &source)?;
                let candidate = &offer.detail.candidate;
                // A question for `a` also finds what is called `a-1`.
                let fits = some.contains(&candidate.name)
                    && [self.record.arch.as_str(), "noarch"].contains(&candidate.arch.as_str())
                    && wanted(&candidate.repository);
                if fits {
                    by_name
                        .entry(candidate.name.clone())
                        .or_default()
                        .push(offer);
                }
            }
        }
        let mut found = Vec::new();
        for (_, offers) in by_name {
            found.extend(self.choose(offers, request, progress)?);
        }
        Ok(Lookup {
            found,
            indexes: asked.iter().map(|index| index.described(&source)).collect(),
        })
    }

    /// Asks DNF about the lists that are here, without fetching any.
    fn ask(&self, words: &[&str], progress: Progress) -> Result<String> {
        let fixed = [r#""$@""#, "--quiet", "--cacheonly"];
        let words: Vec<_> = [crate::root::DNF]
            .into_iter()
            .chain(fixed[1..].iter().copied())
            .chain(words.iter().copied())
            .collect();
        self.script(fixed[0], &words, progress)
    }

    /// The newest offer that fits, as DNF takes it.
    fn choose(
        &self,
        offers: Vec<Offer>,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<Option<PackageDetail>> {
        let mut best: Option<Offer> = None;
        for offer in offers {
            if let Some(constraint) = &request.version {
                let order = self.compare(&offer.complete, constraint.version.as_str(), progress)?;
                let fits = match constraint.relation {
                    Relation::Equal => order == 0,
                    Relation::AtLeast => order >= 0,
                    Relation::AtMost => order <= 0,
                    Relation::Newer => order > 0,
                    Relation::Older => order < 0,
                };
                if !fits {
                    continue;
                }
            }
            let is_newer = match &best {
                None => true,
                Some(best) if best.complete == offer.complete => false,
                Some(best) => self.compare(&offer.complete, &best.complete, progress)? > 0,
            };
            if is_newer {
                best = Some(offer);
            }
        }
        Ok(best.map(|offer| offer.detail))
    }

    /// RPM's own order: negative, 0 or positive.
    pub fn compare(&self, left: &str, right: &str, progress: Progress) -> Result<i32> {
        let plain = |c: char| c.is_ascii_alphanumeric() || ".:_~^+-".contains(c);
        if ![left, right]
            .iter()
            .all(|version| version.chars().all(plain))
        {
            return Err(malformed());
        }
        let question = format!("%{{lua: print(rpm.vercmp('{left}', '{right}'))}}");
        let order = self.script(r#"rpm --eval "$1""#, &[&question], progress)?;
        order.trim().parse().map_err(|_| malformed())
    }
}

fn offer(line: &str, source: &SourceId) -> Result<Offer> {
    let fields: Vec<_> = line.splitn(9, '\t').collect();
    let [
        name,
        complete,
        arch,
        repository,
        download,
        installed,
        license,
        url,
        summary,
    ] = fields[..]
    else {
        return Err(malformed());
    };
    let known = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    Ok(Offer {
        complete: complete.to_owned(),
        detail: PackageDetail {
            candidate: PackageCandidate {
                name: name.to_owned(),
                source_id: source.clone(),
                repository: repository.to_owned(),
                version_raw: version(complete).to_owned(),
                arch: arch.to_owned(),
                description: known(summary),
            },
            url: known(url),
            licenses: known(license).map(|license| vec![license]),
            download_size_raw: known(download).map(|size| format!("{size} B")),
            installed_size_raw: known(installed).map(|size| format!("{size} B")),
            // DNF has answered for all of its lists, and not with a record.
            raw: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offer_keeps_its_epoch() {
        let source = "fedora".parse().unwrap();
        let line =
            "vim\t2:9.2-1.fc45\tx86_64\tupdates\t100\t200\tVim AND MIT\thttps://v\tAn\teditor";
        let found = offer(line, &source).unwrap();
        assert_eq!(found.detail.candidate.version_raw, "2:9.2-1.fc45");
        assert_eq!(
            found.detail.candidate.description.as_deref(),
            Some("An\teditor")
        );
        let plain = offer(&line.replace("2:9.2", "0:9.2"), &source).unwrap();
        assert_eq!(plain.detail.candidate.version_raw, "9.2-1.fc45");
        assert_eq!(plain.complete, "0:9.2-1.fc45");
        assert!(offer("vim\t2:9.2-1.fc45", &source).is_err());
    }
}
