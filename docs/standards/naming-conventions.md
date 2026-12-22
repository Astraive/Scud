# Scud naming conventions

Scud is the package-management repository. Follow Rust conventions internally and Linux CLI conventions externally.

## Paths and filenames

- Use lowercase kebab-case for the repository slug (`scud`), ordinary directories (`package-registry/`), and documentation files (`package-specification.md`).
- Keep conventional entry-point names such as `README.md`, `AGENTS.md`, `LICENSE`, and `Cargo.toml`. Use kebab-case for scripts and configuration filenames unless the tool requires a fixed name.
- Use slash-separated branch names with kebab-case segments, such as `codex/package-registry`; follow the existing repository commit convention. Avoid paths that differ only by case.

## Rust and system code

| Entity | Convention | Example |
| --- | --- | --- |
| Rust crate | kebab-case | `scud-core` |
| Rust module, module directory, source file | snake_case | `package_resolver`, `package_resolver/`, `package_resolver.rs` |
| Struct, enum, variant, trait, type alias, generic parameter | PascalCase | `PackageManifest`, `PackageBackend`, `T` |
| Function, method, field, variable, macro | snake_case | `resolve_dependencies()`, `package_name` |
| Constant, static, environment variable | SCREAMING_SNAKE_CASE | `MAX_RETRIES`, `GLOBAL_REGISTRY`, `SCUD_CACHE_DIR` |
| Lifetime | lowercase | `'a`, `'ctx` |
| Cargo feature and CLI flag | kebab-case | `native-backend`, `--dry-run` |
| Database table and column | snake_case | `installed_packages`, `created_at` |
| CLI subcommand and API path segment | kebab-case | `list-installed`, `/api/package-registry` |
| Event or telemetry identifier | dot.case | `scud.package.installed` |
| Namespaced resource ID | colon-separated | `scud:package:firefox` |

Cargo package names can contain hyphens; Rust imports use the underscore form where applicable.

## Project-specific names

- Package, backend, and environment identifiers: `visual-studio-code`, `arch-native`, and `python-development`; registry path: `official/firefox`.
- Manifest: `scud.toml`; key: `package_name`; SemVer example: `1.2.0`; archive example: `firefox-1.2.0-x86_64.scud`.
- CLI example: `scud list --scope system`; environment variable: `SCUD_CACHE_DIR`; event: `scud.package.removed`.
- Proposed layout examples: `crates/scud-core/`, `crates/scud-cli/`, `crates/scud-resolver/`, `crates/scud-registry/`, `crates/scud-sandbox/`, `schemas/package-manifest.schema.json`, and `examples/`. An adapter is a crate of its own, named after the native tool: `adapters/pacman/` holds `scud-adapter-pacman`. See the [crate layout decision](../decisions/scud-core-001.md).

## Compatibility and verification

Use snake_case for Rust fields and TOML keys (for example, `package_name`). Use camelCase for new JSON fields and TypeScript interfaces where applicable. Convert at the serialization boundary and test the serialized keys. Use format-specific types or adapters if TOML and JSON require different spellings. Preserve existing flags, properties, endpoints, and identifiers unless the change includes a coordinated migration.

Run the repository’s configured checks. Use rustfmt and Clippy for Rust, and shell checks where configured. Verify exact case in links and imports.

Examples illustrate conventions and proposed layouts, not current implementation or support.
