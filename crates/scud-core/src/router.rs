use std::cmp::Ordering;

use crate::{
    ApplyOutcome, Backend, BackendFailure, Capability, Cause, EffectiveSettings, EnvironmentRecord,
    Error, InstalledPackage, Lookup, Operation, PackageCandidate, PackageDetail, PackageIndex,
    PackageRequest, PackageSelector, SourceId, StateCode, Target, TargetIdentity,
};

/// Chooses the one target of a request and dispatches to the backend that owns it.
///
/// Policy, target and capability are all settled first. A refused request never reaches a
/// backend operation.
pub struct Router<'a> {
    backends: &'a [&'a dyn Backend],
    settings: &'a EffectiveSettings,
}

/// What a backend returned, and the target it speaks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer<T> {
    pub target: TargetIdentity,
    pub value: T,
}

type Progress<'p> = &'p mut dyn FnMut(&str);

/// One environment and the backend that reported it.
#[derive(Clone)]
struct Bound<'a> {
    backend: &'a dyn Backend,
    record: EnvironmentRecord,
}

impl<'a> Router<'a> {
    pub fn new(backends: &'a [&'a dyn Backend], settings: &'a EffectiveSettings) -> Self {
        Self { backends, settings }
    }

    /// The environment that an operation without a package would use. It asks the backends which
    /// environments they have and dispatches nothing.
    pub fn target(&self, operation: Operation) -> Result<TargetIdentity, Error> {
        let bound = self
            .bind(None)
            .map_err(|cause| Error::new(cause, Some(operation)))?;
        Ok(Target::bind(bound.backend.id(), &bound.record)
            .identity()
            .clone())
    }

    pub fn inventory(&self, progress: Progress) -> Result<Answer<Vec<InstalledPackage>>, Error> {
        let bound = self
            .bind(None)
            .map_err(|cause| Error::new(cause, Some(Operation::Inventory)))?;
        bound.dispatch(Operation::Inventory, Capability::Inventory, |target| {
            let mut packages = bound.backend.inventory(target, progress)?;
            packages.sort();
            Ok(packages)
        })
    }

    pub fn search(
        &self,
        selector: &PackageSelector,
        progress: Progress,
    ) -> Result<Answer<Lookup<PackageCandidate>>, Error> {
        let (bound, request) = self
            .route(selector)
            .map_err(|cause| Error::new(cause, Some(Operation::Search)))?;
        bound.dispatch(Operation::Search, Capability::Search, |target| {
            let mut lookup = bound.backend.search(target, &request, progress)?;
            check_sources(lookup.found.iter(), &request)?;
            lookup.found.sort();
            Ok(lookup)
        })
    }

    /// Finds the one candidate that the selector names. A name that fits several is an error,
    /// because picking one of them would be a guess.
    pub fn info(
        &self,
        selector: &PackageSelector,
        progress: Progress,
    ) -> Result<Answer<(PackageDetail, Vec<PackageIndex>)>, Error> {
        let (bound, request) = self
            .route(selector)
            .map_err(|cause| Error::new(cause, Some(Operation::Info)))?;
        let Answer { target, value } =
            bound.dispatch(Operation::Info, Capability::Info, |target| {
                let lookup = bound.backend.info(target, &request, progress)?;
                check_sources(lookup.found.iter().map(|found| &found.candidate), &request)?;
                Ok(lookup)
            })?;
        let mut found = value.found;
        found.sort();
        if found.len() == 1 {
            return Ok(Answer {
                target,
                value: (found.remove(0), value.indexes),
            });
        }
        let cause = match found.as_slice() {
            [] => Cause::PackageNotFound(selector.clone()),
            several => Cause::AmbiguousPackage(
                several
                    .iter()
                    .map(|PackageDetail { candidate, .. }| {
                        format!(
                            "{}:{}/{}",
                            candidate.source_id, candidate.repository, candidate.name
                        )
                    })
                    .collect(),
            ),
        };
        Err(Error {
            target: Some(Box::new(target)),
            ..Error::new(cause, Some(Operation::Info))
        })
    }

    pub fn apply(
        &self,
        selector: &PackageSelector,
        progress: Progress,
    ) -> Result<Answer<ApplyOutcome>, Error> {
        let (bound, request) = self
            .route(selector)
            .map_err(|cause| Error::new(cause, Some(Operation::Apply)))?;
        bound.dispatch(Operation::Apply, Capability::Apply, |target| {
            bound.backend.apply(target, &request, progress)
        })
    }

    fn route(&self, selector: &PackageSelector) -> Result<(Bound<'a>, PackageRequest), Cause> {
        if let Some(source) = &selector.source
            && let Some(origin) = self.settings.exclusion(source)
        {
            return Err(Cause::SourceRefused {
                refused: source.clone(),
                excluded_by: origin.clone(),
            });
        }
        let bound = self.bind(selector.source.as_ref())?;
        let mut sources = bound.record.sources.clone();
        sources.retain(|source| {
            selector
                .source
                .as_ref()
                .is_none_or(|requested| requested == source)
                && self.settings.exclusion(source).is_none()
        });
        if sources.is_empty() {
            return Err(Cause::NoPermittedSource(bound.record.environment_id));
        }
        let request = PackageRequest {
            repository: selector.repository.clone(),
            name: selector.name.clone(),
            version: selector.version.clone(),
            sources,
        };
        Ok((bound, request))
    }

    /// Finds the environment that the settings name or, without one, the only one that fits.
    fn bind(&self, source: Option<&SourceId>) -> Result<Bound<'a>, Cause> {
        let (mut known, mut unanswered) = (Vec::new(), None);
        for &backend in self.backends {
            match backend.environments() {
                Ok(records) => {
                    known.extend(records.into_iter().map(|record| Bound { backend, record }))
                }
                Err(failure) => {
                    unanswered.get_or_insert(Cause::Backend {
                        backend: backend.id().clone(),
                        failure,
                    });
                }
            }
        }
        let serves =
            |bound: &Bound| source.is_none_or(|source| bound.record.sources.contains(source));
        let scope = &self.settings.scope;

        if let Some(named) = &self.settings.environment {
            let mut matches = known
                .iter()
                .filter(|bound| bound.record.environment_id == named.value);
            let found = matches.next();
            if let Some(duplicate) = matches.next() {
                return Err(Cause::Backend {
                    backend: duplicate.backend.id().clone(),
                    failure: BackendFailure::Unknown(StateCode::new("duplicate-environment-id")),
                });
            }
            let Some(found) = found else {
                // A backend that did not answer may own it, so its absence is not established.
                return Err(unanswered.unwrap_or(Cause::UnknownEnvironment(named.value.clone())));
            };
            // Environment and scope can disagree. The one from the stronger layer counts.
            let in_scope = found.record.owner.scope() == scope.value;
            let strength = named.origin.layer.cmp(&scope.origin.layer);
            if !in_scope && strength == Ordering::Equal {
                return Err(Cause::ScopeConflict {
                    environment: named.value.clone(),
                    scope: scope.value,
                    scoped_by: scope.origin.clone(),
                });
            }
            if in_scope || strength == Ordering::Greater {
                return match source {
                    Some(source) if !serves(found) => Err(Cause::SourceConflict {
                        requested: source.clone(),
                        environment: named.value.clone(),
                    }),
                    _ => Ok(found.clone()),
                };
            }
        }

        // The only match among the backends that answered may not be the only match there is.
        if let Some(cause) = unanswered {
            return Err(cause);
        }
        known.retain(|bound| bound.record.owner.scope() == scope.value && serves(bound));
        match known.len() {
            0 => Err(Cause::NoEnvironment(scope.value)),
            1 => Ok(known.remove(0)),
            _ => Err(Cause::AmbiguousEnvironment(
                known
                    .into_iter()
                    .map(|bound| bound.record.environment_id)
                    .collect(),
            )),
        }
    }
}

/// The request limits the sources. A backend that ignores the limit is not trusted.
fn check_sources<'c>(
    mut found: impl Iterator<Item = &'c PackageCandidate>,
    request: &PackageRequest,
) -> Result<(), BackendFailure> {
    if found.all(|candidate| request.sources.contains(&candidate.source_id)) {
        Ok(())
    } else {
        Err(BackendFailure::Unknown(StateCode::new(
            "unrequested-source",
        )))
    }
}

impl Bound<'_> {
    fn dispatch<T>(
        &self,
        operation: Operation,
        capability: Capability,
        call: impl FnOnce(&Target) -> Result<T, BackendFailure>,
    ) -> Result<Answer<T>, Error> {
        let target = Target::bind(self.backend.id(), &self.record);
        let result = self
            .backend
            .capabilities(&target)
            .and_then(|supported| {
                if supported.contains(&capability) {
                    call(&target)
                } else {
                    Err(BackendFailure::Unsupported)
                }
            })
            .map_err(|failure| match failure {
                BackendFailure::Unsupported => Cause::MissingCapability {
                    backend: self.backend.id().clone(),
                    capability,
                },
                failure => Cause::Backend {
                    backend: self.backend.id().clone(),
                    failure,
                },
            });
        let identity = target.identity().clone();
        match result {
            Ok(value) => Ok(Answer {
                target: identity,
                value,
            }),
            Err(cause) => Err(Error {
                cause: Box::new(cause),
                operation: Some(operation),
                target: Some(Box::new(identity)),
            }),
        }
    }
}
