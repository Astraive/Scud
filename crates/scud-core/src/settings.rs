use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    ConfiguredSource, Ecosystem, EnvironmentId, PackageName, PackageSelector, RepositoryName,
    Scope, SourceDescriptor, SourceId,
};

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
    #[serde(default)]
    sources: Vec<SourceTable>,
    #[serde(default)]
    applications: Vec<Application>,
}

/// Packages that somebody has checked to be the same application. A common name alone never
/// makes such a group. Its ID is for people and names no package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Application {
    pub id: PackageName,
    /// Each one as `source:name`.
    pub packages: BTreeSet<String>,
}

impl Application {
    fn check(&self) -> Result<(), String> {
        for text in &self.packages {
            let selector = text.parse::<PackageSelector>().ok();
            let exact = selector.is_some_and(|selector| {
                selector.source.is_some()
                    && selector.repository.is_none()
                    && selector.version.is_none()
            });
            if !exact {
                return Err(format!(
                    "application `{}`: `{text}` is not a `source:package`",
                    self.id
                ));
            }
        }
        Ok(())
    }
}

/// One `[[sources]]` table.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceTable {
    id: SourceId,
    ecosystem: Ecosystem,
    distribution: String,
    release: String,
    suite: Option<String>,
    origin: String,
    arch: String,
    repositories: Vec<RepositoryName>,
    mirrors: Vec<String>,
    keyring: PathBuf,
    #[serde(default = "default_timeout")]
    timeout_seconds: u16,
    #[serde(default = "default_max_age")]
    max_age_days: u16,
}

fn default_timeout() -> u16 {
    300
}

fn default_max_age() -> u16 {
    7
}

impl SourceTable {
    /// The descriptor, or what is wrong with it. It becomes part of addresses, file names and
    /// messages, so each part may only hold what such a name needs.
    fn check(self) -> Result<SourceDescriptor, String> {
        let id = &self.id;
        let plain = |text: &str| {
            !text.is_empty()
                && text.len() <= 64
                && !text.starts_with(['-', '.'])
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        for (field, value) in [
            ("distribution", &self.distribution),
            ("release", &self.release),
            ("arch", &self.arch),
        ]
        .into_iter()
        .chain(self.suite.as_ref().map(|suite| ("suite", suite)))
        {
            if !plain(value) {
                return Err(format!("source `{id}`: `{field}` is not a plain name"));
            }
        }
        if self.origin.is_empty() || self.origin.chars().any(char::is_control) {
            return Err(format!("source `{id}`: `origin` is empty or not one line"));
        }
        match (self.ecosystem, &self.suite) {
            (Ecosystem::Apt, None) => {
                return Err(format!(
                    "source `{id}`: an apt repository needs its `suite`"
                ));
            }
            (Ecosystem::Rpm, Some(_)) => {
                return Err(format!("source `{id}`: an rpm repository has no `suite`"));
            }
            // Each one has a signature of its own, so it is a source of its own.
            (Ecosystem::Rpm, None) if self.repositories.len() > 1 => {
                return Err(format!(
                    "source `{id}`: an rpm source has one repository; configure another source \
                     for the next one"
                ));
            }
            _ => {}
        }
        let repositories: BTreeSet<_> = self.repositories.iter().collect();
        if repositories.is_empty() || repositories.len() != self.repositories.len() {
            return Err(format!(
                "source `{id}`: `repositories` is empty or names one twice"
            ));
        }
        if self.mirrors.is_empty() {
            return Err(format!("source `{id}` has no mirror"));
        }
        for mirror in &self.mirrors {
            let rest = ["https://", "http://", "file:///"]
                .iter()
                .find_map(|scheme| mirror.strip_prefix(scheme));
            // An `@` would hold a password, which must not be in a file that others may read.
            let valid = rest.is_some_and(|rest| {
                !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_graphic())
                    && !rest.contains(['@', '?', '#', '[', ']', '{', '}', '\\'])
            });
            if !valid {
                return Err(format!(
                    "source `{id}`: a mirror is a plain http, https or file address without a \
                     password or query"
                ));
            }
        }
        if !self.keyring.is_absolute() {
            return Err(format!("source `{id}`: `keyring` is not an absolute path"));
        }
        if self.timeout_seconds == 0 || self.max_age_days == 0 {
            return Err(format!("source `{id}`: a limit of zero allows nothing"));
        }
        Ok(SourceDescriptor {
            id: self.id,
            ecosystem: self.ecosystem,
            distribution: self.distribution,
            release: self.release,
            suite: self.suite,
            origin: self.origin,
            arch: self.arch,
            repositories: self.repositories,
            mirrors: self
                .mirrors
                .iter()
                .map(|mirror| mirror.trim_end_matches('/').to_owned())
                .collect(),
            keyring: self.keyring,
            timeout_seconds: self.timeout_seconds,
            max_age_days: self.max_age_days,
        })
    }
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
    sources: Vec<ConfiguredSource>,
    applications: Vec<Application>,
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
        let mut sources: Vec<ConfiguredSource> = Vec::new();
        for table in settings.sources {
            let descriptor = table.check().map_err(|reason| invalid(&reason))?;
            if sources
                .iter()
                .any(|known| known.descriptor.id == descriptor.id)
            {
                return Err(invalid(&format!(
                    "source `{}` is configured twice",
                    descriptor.id
                )));
            }
            sources.push(ConfiguredSource {
                descriptor,
                configured_by: origin("sources"),
            });
        }
        for application in &settings.applications {
            application.check().map_err(|reason| invalid(&reason))?;
        }
        Ok(Self {
            sources,
            applications: settings.applications,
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
            sources: Vec::new(),
            applications: Vec::new(),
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
    /// The sources that Scud reads itself, weakest layer first. An ID that two layers bind to
    /// different sources is in here twice, and whoever uses them has to refuse that.
    #[serde(default)]
    pub configured_sources: Vec<ConfiguredSource>,
    /// The applications of every layer.
    #[serde(default)]
    pub applications: Vec<Application>,
    /// The sources that the user disabled, and the record of that.
    #[serde(default)]
    pub disabled_sources: BTreeMap<SourceId, Origin>,
}

impl EffectiveSettings {
    /// Combines layers in any order. The built-in default is system scope, the native host.
    pub fn resolve(layers: Vec<LayerSettings>) -> Self {
        let (mut scopes, mut environments, mut limits) = (Vec::new(), Vec::new(), Vec::new());
        let mut configured_sources: Vec<ConfiguredSource> = Vec::new();
        let mut applications = Vec::new();
        for layer in layers {
            applications.extend(layer.applications);
            for source in layer.sources {
                let repeated = configured_sources
                    .iter()
                    .any(|known| known.descriptor == source.descriptor);
                if !repeated {
                    configured_sources.push(source);
                }
            }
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
            configured_sources,
            applications,
            disabled_sources: BTreeMap::new(),
        }
    }

    /// The same settings for a request that belongs to one environment.
    #[must_use]
    pub fn within(mut self, environment: EnvironmentId) -> Self {
        self.environment = Some(Setting {
            value: environment,
            origin: Origin {
                layer: Layer::Invocation,
                file: None,
                field: "the chosen package".to_owned(),
            },
            overridden: Vec::new(),
        });
        self
    }

    /// The setting that excludes `source`, if one does.
    pub fn exclusion(&self, source: &SourceId) -> Option<&Origin> {
        let limits = self.sources.as_ref().map_or(&[][..], |all| &all.limits);
        excluding(limits, source)
            .map(|limit| &limit.origin)
            .or_else(|| self.disabled_sources.get(source))
    }
}
