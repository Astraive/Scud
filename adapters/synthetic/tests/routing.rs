//! The core boundary: which requests reach a backend, and how its answers come back.

use std::{collections::BTreeSet, time::SystemTime};

use scud_adapter_synthetic::{CallResult, SyntheticBackend};
use scud_core::{
    Approval, ApprovalMethod, AuthorizedPlan, Backend, BackendFailure, BackendId, Capability,
    Cause, ChangeRequest, Completion, Domain, EffectiveSettings, EnvironmentRecord, Error,
    InstalledPackage, LayerSettings, Lookup, Operation, PackageCandidate, PackageDetail,
    PackageRequest, PackageSelector, Plan, Retry, Router, Scope, Status, Target,
};
use serde_json::json;

const LAB: &str = include_str!("fixtures/lab.json");

fn lab() -> SyntheticBackend {
    SyntheticBackend::from_json(LAB).unwrap()
}

/// One system environment that can apply and reports `state` when it does.
fn writable(state: &str) -> SyntheticBackend {
    changed_fixture(|environment| environment["apply"] = json!(state))
}

fn changed_fixture(change: impl FnOnce(&mut serde_json::Value)) -> SyntheticBackend {
    let mut fixture = serde_json::from_str(include_str!("fixtures/change.json")).unwrap();
    let whole: &mut serde_json::Value = &mut fixture;
    change(&mut whole["environments"][0]);
    SyntheticBackend::from_json(&fixture.to_string()).unwrap()
}

fn choose(scope: Option<Scope>, environment: Option<&str>) -> EffectiveSettings {
    let environment = environment.map(|id| id.parse().unwrap());
    EffectiveSettings::resolve(vec![LayerSettings::invocation(scope, environment)])
}

fn package(text: &str) -> PackageSelector {
    text.parse().unwrap()
}

fn search(
    backend: &SyntheticBackend,
    settings: &EffectiveSettings,
    text: &str,
) -> Result<Vec<String>, Error> {
    let backends: [&dyn Backend; 1] = [backend];
    let answer = Router::new(&backends, settings).search(&package(text), &mut |_| {})?;
    Ok(answer
        .value
        .found
        .into_iter()
        .map(|found| found.name)
        .collect())
}

fn prepare(backend: &SyntheticBackend) -> Result<Plan, Error> {
    let (backends, settings): ([&dyn Backend; 1], _) = ([backend], choose(None, None));
    let router = Router::new(&backends, &settings);
    router.prepare(ChangeRequest::Install, Some(&package("jq")), &mut |_| {})
}

fn apply(backend: &SyntheticBackend) -> Result<Completion, Error> {
    let (backends, settings): ([&dyn Backend; 1], _) = ([backend], choose(None, None));
    let router = Router::new(&backends, &settings);
    let plan = prepare(backend)?;
    let approval = Approval {
        plan: plan.id.clone(),
        actor_uid: 0,
        method: ApprovalMethod::PlanId,
        approved_at: SystemTime::UNIX_EPOCH.into(),
    };
    let evidence = router.verify(&plan, &mut |_| {})?;
    let authorized = AuthorizedPlan::new(plan, &approval, &evidence).unwrap();
    router.apply(&authorized, "test", &mut |_| {})
}

fn dispatched(backend: &SyntheticBackend) -> Vec<Capability> {
    let calls = backend.calls();
    calls.iter().map(|call| call.operation).collect()
}

#[test]
fn reads_reach_the_selected_environment_only() {
    let backend = lab();
    assert_eq!(
        search(&backend, &choose(None, None), "jq").unwrap(),
        ["jq", "jq-git"]
    );
    assert_eq!(
        search(&backend, &choose(None, Some("guest")), "jq").unwrap(),
        ["jq"]
    );

    let calls = backend.calls();
    let bound: Vec<_> = calls
        .iter()
        .map(|call| call.target.environment_id.as_str())
        .collect();
    assert_eq!(bound, ["native", "guest"]);
    // Same display name and generation, yet two identities.
    assert_eq!(calls[0].target.name, calls[1].target.name);
    assert_eq!(calls[0].target.generation, calls[1].target.generation);
    assert_ne!(calls[0].target, calls[1].target);
    backend.check_read_only().unwrap();
}

#[test]
fn a_source_prefix_and_version_narrow_the_request() {
    let backend = lab();
    let settings = choose(None, None);
    assert_eq!(search(&backend, &settings, "arch:jq").unwrap(), ["jq"]);
    assert_eq!(search(&backend, &settings, "jq>=1.8").unwrap(), ["jq-git"]);
    assert_eq!(search(&backend, &settings, "jq=1.7.1-2").unwrap(), ["jq"]);
}

#[test]
fn a_source_that_the_environment_does_not_serve_is_refused_before_dispatch() {
    let backend = lab();
    let error = search(&backend, &choose(None, Some("native")), "ubuntu:jq").unwrap_err();
    assert!(
        matches!(*error.cause, Cause::SourceConflict { .. }),
        "{error}"
    );
    assert_eq!(backend.calls(), []);
    // The same selectors in the environment that serves them do go through.
    search(&backend, &choose(None, Some("guest")), "ubuntu:jq").unwrap();
    assert_eq!(backend.calls().len(), 1);
}

#[test]
fn environment_and_scope_must_agree_within_a_layer() {
    let backend = lab();
    let error = search(&backend, &choose(Some(Scope::User), Some("native")), "jq").unwrap_err();
    assert!(
        matches!(*error.cause, Cause::ScopeConflict { .. }),
        "{error}"
    );
    let error = search(&backend, &choose(Some(Scope::User), None), "jq").unwrap_err();
    assert!(
        matches!(*error.cause, Cause::AmbiguousEnvironment(_)),
        "{error}"
    );
    let error = search(&backend, &choose(None, Some("absent")), "jq").unwrap_err();
    assert!(
        matches!(*error.cause, Cause::UnknownEnvironment(_)),
        "{error}"
    );
    assert_eq!(backend.calls(), []);
}

#[test]
fn an_absent_apply_capability_refuses_dispatch_before_any_mutation() {
    let backend = changed_fixture(|environment| {
        environment["capabilities"] = json!(["info"]);
    });
    let error = prepare(&backend).unwrap_err();
    assert!(
        matches!(*error.cause, Cause::MissingCapability { .. }),
        "{error}"
    );
    assert_eq!(error.cause.domain(), Domain::Capability);
    assert_eq!(error.operation, Some(Operation::Install));
    assert_eq!(error.target.unwrap().environment_id.as_str(), "native");
    assert_eq!(dispatched(&backend), [Capability::Info]);
    backend.check_read_only().unwrap();

    // Every other capability together still does not add up to `apply`.
    let backend = changed_fixture(|environment| {
        environment["capabilities"] = json!([
            "inventory",
            "search",
            "info",
            "prepare",
            "verify",
            "reconcile",
            "recovery",
            "offline"
        ]);
    });
    assert_eq!(
        apply(&backend).unwrap_err().cause.code(),
        "missing-capability"
    );
    backend.check_read_only().unwrap();
}

#[test]
fn a_failed_capability_probe_is_not_a_missing_capability() {
    let mut fixture: serde_json::Value = serde_json::from_str(LAB).unwrap();
    fixture["environments"][0]["probeFailure"] = json!("unavailable");
    let backend = SyntheticBackend::from_json(&fixture.to_string()).unwrap();
    let error = search(&backend, &choose(None, Some("native")), "jq").unwrap_err();
    assert_eq!(error.cause.code(), "backend-unavailable");
    assert_eq!(error.cause.retry(), Retry::Safe);
    assert_eq!(error.target.unwrap().environment_id.as_str(), "native");
    assert_eq!(backend.calls(), []);
}

#[test]
fn a_mutation_fails_the_read_only_check_with_its_trace() {
    let backend = writable("changed");
    assert!(apply(&backend).unwrap().succeeded);
    let error = backend.check_read_only().unwrap_err();
    assert_eq!(error.trace.len(), 4);
    assert_eq!(error.trace[3].operation, Capability::Apply);
    assert!(error.to_string().contains("4. Apply in native"), "{error}");

    // A mutation that the backend refuses is still a mutation call.
    let backend = writable("permission-denied");
    apply(&backend).unwrap_err();
    backend.check_read_only().unwrap_err();
}

#[test]
fn invalid_input_differs_from_an_unavailable_authority() {
    let invalid = "ubuntu:".parse::<PackageSelector>().unwrap_err();
    let invalid = Error::new(invalid, Some(Operation::Search));
    assert_eq!(invalid.cause.domain(), Domain::Request);
    assert_eq!(invalid.cause.status(), Status::Rejected);
    assert_eq!(invalid.cause.retry(), Retry::Never);

    let backend = lab();
    let unavailable = search(&backend, &choose(None, Some("offline")), "jq").unwrap_err();
    assert_eq!(unavailable.cause.domain(), Domain::Backend);
    assert_eq!(unavailable.cause.status(), Status::Failed);
    assert_eq!(unavailable.cause.retry(), Retry::Safe);
    assert_eq!(unavailable.operation, Some(Operation::Search));
    assert_eq!(
        unavailable.target.unwrap().environment_id.as_str(),
        "offline"
    );
}

#[test]
fn the_trace_separates_no_match_from_a_failed_lookup() {
    let backend = lab();
    assert_eq!(
        search(&backend, &choose(None, Some("guest")), "jq").unwrap(),
        ["jq"]
    );
    assert!(
        search(&backend, &choose(None, Some("guest")), "absent")
            .unwrap()
            .is_empty()
    );
    search(&backend, &choose(None, Some("offline")), "jq").unwrap_err();
    let results: Vec<_> = backend
        .calls()
        .into_iter()
        .map(|call| call.result)
        .collect();
    assert_eq!(
        results,
        [
            CallResult::Found(1),
            CallResult::Found(0),
            CallResult::Failed(BackendFailure::Unavailable)
        ]
    );
}

#[test]
fn a_backend_that_does_not_answer_hides_no_environment() {
    let backend = SyntheticBackend::from_json(
        r#"{ "backend": "silent", "failure": "unavailable", "environments": [] }"#,
    )
    .unwrap();
    let lab = lab();
    let backends: [&dyn Backend; 2] = [&backend, &lab];
    let search = |settings| Router::new(&backends, &settings).search(&package("jq"), &mut |_| {});
    // "Not configured" and "the only one" are both claims that need every backend's answer.
    for settings in [choose(None, Some("absent")), choose(None, None)] {
        let error = search(settings).unwrap_err();
        assert_eq!(error.cause.code(), "backend-unavailable");
    }
    // An environment named by ID and found does not depend on the others.
    search(choose(None, Some("native"))).unwrap();

    // Nor does looking one up by its ID, which otherwise says that it is gone.
    let settings = choose(None, None);
    let identify = |backends: &[&dyn Backend], id: &str| {
        Router::new(backends, &settings).identify(&id.parse().unwrap())
    };
    assert!(identify(&backends, "native").unwrap().is_some());
    assert_eq!(
        identify(&backends, "absent").unwrap_err().code(),
        "backend-unavailable"
    );
    assert_eq!(identify(&[&lab], "absent").unwrap(), None);
}

#[test]
fn two_environments_with_one_id_are_a_backend_fault() {
    let mut fixture: serde_json::Value = serde_json::from_str(LAB).unwrap();
    fixture["environments"][1]["environmentId"] = json!("native");
    let backend = SyntheticBackend::from_json(&fixture.to_string()).unwrap();
    let error = search(&backend, &choose(None, Some("native")), "jq").unwrap_err();
    assert!(
        error.to_string().contains("duplicate-environment-id"),
        "{error}"
    );
    assert_eq!(backend.calls(), []);
}

/// Answers every search with everything it has.
struct Careless(SyntheticBackend);

impl Backend for Careless {
    fn id(&self) -> &BackendId {
        self.0.id()
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>, BackendFailure> {
        self.0.environments()
    }

    fn capabilities(&self, target: &Target) -> Result<BTreeSet<Capability>, BackendFailure> {
        self.0.capabilities(target)
    }

    fn inventory(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure> {
        self.0.inventory(target, progress)
    }

    fn search(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageCandidate>, BackendFailure> {
        self.0.search(target, &everywhere(request), progress)
    }

    fn info(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageDetail>, BackendFailure> {
        self.0.info(target, &everywhere(request), progress)
    }
}

fn everywhere(request: &PackageRequest) -> PackageRequest {
    PackageRequest {
        sources: ["arch", "aur"].map(|source| source.parse().unwrap()).into(),
        ..request.clone()
    }
}

#[test]
fn candidates_from_a_source_that_was_not_requested_are_not_passed_on() {
    let backend = Careless(lab());
    let (backends, settings): ([&dyn Backend; 1], _) = ([&backend], choose(None, None));
    let router = Router::new(&backends, &settings);
    for error in [
        router.search(&package("arch:jq"), &mut |_| {}).unwrap_err(),
        router
            .info(&package("arch:jq-git"), &mut |_| {})
            .unwrap_err(),
    ] {
        assert!(error.to_string().contains("unrequested-source"), "{error}");
    }
}

#[test]
fn only_an_explicit_statement_counts_as_no_changes() {
    let without_actions = |stated: bool| {
        changed_fixture(|environment| {
            environment["proposal"]["actions"] = json!([]);
            environment["proposal"]["nothingToDo"] = json!(stated);
        })
    };
    assert!(prepare(&without_actions(true)).is_ok());
    let error = prepare(&without_actions(false)).unwrap_err();
    assert!(error.to_string().contains("unexplained-proposal"));
    let contradiction =
        changed_fixture(|environment| environment["proposal"]["nothingToDo"] = json!(true));
    prepare(&contradiction).unwrap_err();
    for state in [
        "unchanged",
        "nothing-to-do",
        "",
        "unchanged ",
        "error: /home/someone/secret: 13",
    ] {
        let error = apply(&writable(state)).unwrap_err();
        assert_eq!(error.cause.code(), "unknown-backend-state");
        assert_eq!(error.cause.status(), Status::Failed);
        assert_eq!(error.cause.retry(), Retry::AfterReconcile);
        assert!(
            !error.to_string().contains("secret"),
            "raw host output in {error}"
        );
    }
}

#[test]
fn every_backend_failure_keeps_its_own_status() {
    for (state, status) in [
        ("permission-denied", Status::Unauthorized),
        ("verification-failed", Status::VerificationFailed),
        ("partial", Status::Partial),
        ("unavailable", Status::Failed),
    ] {
        assert_eq!(apply(&writable(state)).unwrap_err().cause.status(), status);
    }
}
