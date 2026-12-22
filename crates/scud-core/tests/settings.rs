use std::{collections::BTreeSet, fs, path::PathBuf};

use scud_core::{EffectiveSettings, Layer, LayerSettings, Scope, SettingsError, SourceId};
use tempfile::TempDir;

struct Files(TempDir);

impl Files {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }
}

fn ids(names: &[&str]) -> BTreeSet<SourceId> {
    names.iter().map(|name| name.parse().unwrap()).collect()
}

#[test]
fn defaults_apply_without_any_file() {
    let missing = Files::new().0.path().join("settings.toml");
    let layer = LayerSettings::read(Layer::User, &missing).unwrap();
    let settings = EffectiveSettings::resolve(vec![layer]);
    assert_eq!(settings.scope.value, Scope::System);
    assert_eq!(settings.scope.origin.layer, Layer::Default);
    assert_eq!(settings.environment, None);
    assert_eq!(settings.sources, None);
}

#[test]
fn an_override_names_its_file_field_and_layer() {
    let files = Files::new();
    let system = files.write(
        "system.toml",
        "schema = 1\nscope = \"system\"\nenvironment = \"native\"\n",
    );
    let user = files.write("user.toml", "schema = 1\nscope = \"user\"\n");
    // The order of the layers must not matter.
    let settings = EffectiveSettings::resolve(vec![
        LayerSettings::read(Layer::User, &user).unwrap(),
        LayerSettings::read(Layer::System, &system).unwrap(),
    ]);

    assert_eq!(settings.scope.value, Scope::User);
    assert_eq!(settings.scope.origin.layer, Layer::User);
    assert_eq!(settings.scope.origin.file.as_deref(), user.to_str());
    assert_eq!(settings.scope.origin.field, "scope");
    let lost: Vec<_> = settings
        .scope
        .overridden
        .iter()
        .map(|lost| lost.origin.layer)
        .collect();
    assert_eq!(lost, [Layer::System, Layer::Default]);

    let environment = settings.environment.unwrap();
    assert_eq!(environment.origin.layer, Layer::System);
    assert_eq!(environment.origin.file.as_deref(), system.to_str());

    let invocation = LayerSettings::invocation(Some(Scope::System), None);
    let user = LayerSettings::read(Layer::User, &user).unwrap();
    let settings = EffectiveSettings::resolve(vec![invocation, user]);
    assert_eq!(settings.scope.value, Scope::System);
    assert_eq!(settings.scope.origin.layer, Layer::Invocation);
    assert_eq!(settings.scope.origin.field, "--scope");
}

#[test]
fn an_unsupported_schema_is_an_error_rather_than_defaults() {
    let files = Files::new();
    let path = files.write(
        "settings.toml",
        "schema = 2\n[policy]\nallowed_sources = []\n",
    );
    assert_eq!(
        LayerSettings::read(Layer::System, &path),
        Err(SettingsError::UnsupportedSchema {
            file: path.display().to_string(),
            found: 2
        })
    );
}

#[test]
fn a_broken_file_is_an_error_rather_than_defaults() {
    let files = Files::new();
    for text in [
        "",
        "scope = \"user\"\n",
        "schema = \"1\"\n",
        "schema = 1\nscope = \"everything\"\n",
        "schema = 1\nenvironment = \"/mnt/root\"\n",
        // camelCase belongs to the JSON output, not to settings.
        "schema = 1\n[policy]\nallowedSources = [\"arch\"]\n",
        "schema = 1\nscope\n",
    ] {
        let path = files.write("settings.toml", text);
        let result = LayerSettings::read(Layer::User, &path);
        assert!(
            matches!(result, Err(SettingsError::Invalid { .. })),
            "{text:?}: {result:?}"
        );
    }
    let directory = files.0.path();
    assert!(matches!(
        LayerSettings::read(Layer::User, directory),
        Err(SettingsError::Unreadable { .. })
    ));
    assert!(matches!(
        LayerSettings::read_required(Layer::User, &directory.join("missing.toml")),
        Err(SettingsError::Unreadable { .. })
    ));
}

#[test]
fn an_error_points_at_the_line() {
    let files = Files::new();
    let path = files.write("settings.toml", "schema = 1\n\ncolour = true\n");
    let error = LayerSettings::read(Layer::User, &path)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("line 3") && error.contains("colour"),
        "{error}"
    );
}

#[test]
fn a_user_file_cannot_widen_the_managed_allowlist() {
    let files = Files::new();
    let system = files.write(
        "system.toml",
        "schema = 1\n[policy]\nallowed_sources = [\"arch\", \"ubuntu\"]\n",
    );
    let user = files.write(
        "user.toml",
        "schema = 1\n[policy]\nallowed_sources = [\"arch\", \"aur\"]\n",
    );
    let settings = EffectiveSettings::resolve(vec![
        LayerSettings::read(Layer::User, &user).unwrap(),
        LayerSettings::read(Layer::System, &system).unwrap(),
    ]);
    let sources = settings.sources.unwrap();
    // `aur` is refused; leaving out `ubuntu` is an ordinary narrowing.
    assert_eq!(sources.permitted, ids(&["arch"]));
    assert_eq!(sources.refused.len(), 1);
    let refused = &sources.refused[0];
    assert_eq!(refused.source_id.as_str(), "aur");
    assert_eq!(refused.requested_by.file.as_deref(), user.to_str());
    assert_eq!(refused.excluded_by.file.as_deref(), system.to_str());
    assert_eq!(refused.excluded_by.field, "policy.allowed_sources");
}
