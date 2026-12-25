use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

const MAX_LENGTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{text:?} is not a valid {kind}: {rule}")]
pub struct IdentifierError {
    kind: &'static str,
    text: String,
    rule: &'static str,
}

/// Defines a validated string type. Each kind stays a distinct Rust type, so a source can never
/// be passed where an environment is expected.
macro_rules! identifier {
    ($(#[$doc:meta])* $name:ident, $kind:literal, $allowed:expr, $rule:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = IdentifierError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                let allowed: fn(char) -> bool = $allowed;
                let valid = !text.is_empty()
                    && text.len() <= MAX_LENGTH
                    && !text.starts_with(['-', '.'])
                    && text.chars().all(allowed);
                if valid {
                    Ok(Self(text.to_owned()))
                } else {
                    Err(IdentifierError {
                        kind: $kind,
                        text: text.chars().take(MAX_LENGTH).collect(),
                        rule: $rule,
                    })
                }
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdentifierError;

            fn try_from(text: String) -> Result<Self, Self::Error> {
                text.parse()
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.')
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '+' | '-')
}

identifier!(
    /// The adapter that owns a package database, such as `pacman`.
    BackendId, "backend ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// The stable ID of one environment. It is not a display name and never a path.
    EnvironmentId, "environment ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// The name that a person gave an environment. It can move to another one; the ID cannot.
    EnvironmentName, "environment name", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// Names one attempt to create an environment, so that repeating it creates nothing new.
    RequestId, "request ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// What Scud stored of a root at one moment.
    CheckpointId, "checkpoint ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// One export of a program. The name of its command can change; the ID cannot.
    ExportId, "export ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// A package source, such as `arch`. It is also the prefix in `arch:jq`.
    SourceId, "source ID", is_id_char,
    "use lowercase letters, digits, `-` and `.`, starting with a letter or digit"
);
identifier!(
    /// One repository of a source, such as `extra`. It is also the qualifier in `arch:extra/jq`.
    RepositoryName, "repository name", is_name_char,
    "use ASCII letters, digits and `@._+-`, not starting with `-` or `.`"
);
identifier!(
    /// A native package name or application ID, kept in the backend's own spelling.
    PackageName, "package name", is_name_char,
    "use ASCII letters, digits and `@._+-`, not starting with `-` or `.`"
);
