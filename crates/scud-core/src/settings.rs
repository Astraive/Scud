use std::{collections::BTreeSet, fmt, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{EnvironmentId, Scope, SourceId};

/// The settings schema this version reads.
const SCHEMA: i64 = 1;

/// Where a value can come from, weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    Default,
    System,
    User,
    Invocation,
}

/// The exact place that set a value: a field in a file, or a flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub layer: Layer,
    pub file: Option<String>,
    /// The snake_case TOML key, or the flag.
    pub field: String,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.file, self.layer) {
            (Some(file), _) => write!(f, "`{}` in {file}", self.field),
            (None, Layer::Default) => write!(f, "the built-in `{}`", self.field),
            (None, _) => write!(f, "`{}`", self.field),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("cannot read settings from {file}: {reason}")]
    Unreadable { file: String, reason: io::ErrorKind },
    #[error("invalid settings in {file}: {reason}")]
    Invalid { file: String, reason: String },
    #[error("{file} uses settings schema {found}; this version of Scud reads schema {SCHEMA}")]
    UnsupportedSchema { file: String, found: i64 },
}

impl SettingsError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Unreadable { .. } => "settings-unreadable",
            Self::Invalid { .. } => "settings-invalid",
            Self::UnsupportedSchema { .. } => "settings-unsupported-schema",
        }
    }
}

/// A settings file. Its snake_case keys are independent of the camelCase names in JSON output.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "schema")]
    _schema: i64,
    scope: Option<Scope>,
    environment: Option<EnvironmentId>,
    #[serde(default)]
    policy: Policy,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    allowed_sources: Option<BTreeSet<SourceId>>,
}

/// The values one layer sets, each with its origin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayerSettings {
    scope: Option<(Scope, Origin)>,
    environment: Option<(EnvironmentId, Origin)>,
    allowed_sources: Option<(BTreeSet<SourceId>, Origin)>,
}

impl LayerSettings {
    /// Reads one settings file. The result is empty when `path` does not exist; every other
    /// problem is an error, so a broken file never falls back to weaker settings.
    pub fn read(layer: Layer, path: &Path) -> Result<Self, SettingsError> {
        let file = path.display().to_string();
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(layer, &file, &text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(SettingsError::Unreadable {
                file,
                reason: error.kind(),
            }),
        }
    }

    /// Like [`read`](Self::read), for a file that was asked for by name and so has to exist.
    pub fn read_required(layer: Layer, path: &Path) -> Result<Self, SettingsError> {
        if let Err(error) = fs::metadata(path) {
            return Err(SettingsError::Unreadable {
                file: path.display().to_string(),
                reason: error.kind(),
            });
        }
        Self::read(layer, path)
    }

    fn parse(layer: Layer, file: &str, text: &str) -> Result<Self, SettingsError> {
        let invalid = |reason: &str| SettingsError::Invalid {
            file: file.to_owned(),
            reason: reason.to_owned(),
        };
        // Check the version before the fields: another version may give them other meanings.
        let table: toml::Table = toml::from_str(text).map_err(|e| invalid(&located(text, &e)))?;
        match table.get("schema").map(toml::Value::as_integer) {
            Some(Some(SCHEMA)) => {}
            Some(Some(found)) => {
                return Err(SettingsError::UnsupportedSchema {
                    file: file.to_owned(),
                    found,
                });
            }
            Some(None) => return Err(invalid("`schema` must be an integer")),
            None => return Err(invalid("`schema` is missing")),
        }
        let settings: File = toml::from_str(text).map_err(|e| invalid(&located(text, &e)))?;
        let origin = |field: &str| Origin {
            layer,
            file: Some(file.to_owned()),
            field: field.to_owned(),
        };
        Ok(Self {
            scope: settings.scope.map(|v| (v, origin("scope"))),
            environment: settings.environment.map(|v| (v, origin("environment"))),
            allowed_sources: settings
                .policy
                .allowed_sources
                .map(|v| (v, origin("policy.allowed_sources"))),
        })
    }

    /// The values given as flags on the command line.
    pub fn invocation(scope: Option<Scope>, environment: Option<EnvironmentId>) -> Self {
        let origin = |field: &str| Origin {
            layer: Layer::Invocation,
            file: None,
            field: field.to_owned(),
        };
        Self {
            scope: scope.map(|v| (v, origin("--scope"))),
            environment: environment.map(|v| (v, origin("--env"))),
            allowed_sources: None,
        }
    }
}

fn located(text: &str, error: &toml::de::Error) -> String {
    let message = error.message();
    match error.span().and_then(|span| text.get(..span.start)) {
        Some(before) => format!("line {}: {message}", before.matches('\n').count() + 1),
        None => message.to_owned(),
    }
}

/// An ordinary setting: the highest layer wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting<T> {
    pub value: T,
    pub origin: Origin,
    /// The values that lost, strongest first.
    pub overridden: Vec<OverriddenSetting<T>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverriddenSetting<T> {
    pub value: T,
    pub origin: Origin,
}

impl<T> Setting<T> {
    fn pick(first: (T, Origin), others: Vec<(T, Origin)>) -> Self {
        let (mut value, mut origin) = first;
        let mut overridden = Vec::new();
        for (mut other, mut other_origin) in others {
            if other_origin.layer > origin.layer {
                std::mem::swap(&mut value, &mut other);
                std::mem::swap(&mut origin, &mut other_origin);
            }
            overridden.push(OverriddenSetting {
                value: other,
                origin: other_origin,
            });
        }
        overridden.sort_by_key(|setting| std::cmp::Reverse(setting.origin.layer));
        Self {
            value,
            origin,
            overridden,
        }
    }
}

/// The source policy. Unlike an ordinary setting, every layer can only narrow it: a source is
/// permitted when every layer that states a list includes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRestriction {
    pub permitted: BTreeSet<SourceId>,
    pub limits: Vec<SourceLimit>,
    /// Sources that a layer asked for and a weaker layer, such as the system policy, excludes.
    pub refused: Vec<RefusedSource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceLimit {
    pub allowed: BTreeSet<SourceId>,
    pub origin: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefusedSource {
    pub source_id: SourceId,
    pub requested_by: Origin,
    pub excluded_by: Origin,
}

impl SourceRestriction {
    fn combine(limits: Vec<(BTreeSet<SourceId>, Origin)>) -> Option<Self> {
        let mut limits: Vec<_> = limits
            .into_iter()
            .map(|(allowed, origin)| SourceLimit { allowed, origin })
            .collect();
        limits.sort_by_key(|limit| limit.origin.layer);
        let mut permitted = limits.first()?.allowed.clone();
        let mut refused = Vec::new();
        for (index, limit) in limits.iter().enumerate() {
            permitted.retain(|source| limit.allowed.contains(source));
            for source in &limit.allowed {
                if let Some(excluding) = excluding(&limits[..index], source) {
                    refused.push(RefusedSource {
                        source_id: source.clone(),
                        requested_by: limit.origin.clone(),
                        excluded_by: excluding.origin.clone(),
                    });
                }
            }
        }
        Some(Self {
            permitted,
            limits,
            refused,
        })
    }
}

fn excluding<'a>(limits: &'a [SourceLimit], source: &SourceId) -> Option<&'a SourceLimit> {
    limits.iter().find(|limit| !limit.allowed.contains(source))
}

/// The settings that apply to one command, with the origin of every value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveSettings {
    pub scope: Setting<Scope>,
    pub environment: Option<Setting<EnvironmentId>>,
    /// Absent when no layer restricts sources.
    pub sources: Option<SourceRestriction>,
}

impl EffectiveSettings {
    /// Combines layers in any order. The built-in default is system scope, the native host.
    pub fn resolve(layers: Vec<LayerSettings>) -> Self {
        let (mut scopes, mut environments, mut limits) = (Vec::new(), Vec::new(), Vec::new());
        for layer in layers {
            scopes.extend(layer.scope);
            environments.extend(layer.environment);
            limits.extend(layer.allowed_sources);
        }
        let default = Origin {
            layer: Layer::Default,
            file: None,
            field: "scope".to_owned(),
        };
        Self {
            scope: Setting::pick((Scope::System, default), scopes),
            environment: environments
                .pop()
                .map(|first| Setting::pick(first, environments)),
            sources: SourceRestriction::combine(limits),
        }
    }

    /// The setting that excludes `source`, if one does.
    pub(crate) fn exclusion(&self, source: &SourceId) -> Option<&Origin> {
        excluding(&self.sources.as_ref()?.limits, source).map(|limit| &limit.origin)
    }
}
