# Contributing to Scud

Before adding or renaming files or identifiers, read the [naming conventions](docs/standards/naming-conventions.md).

Use [GitHub issues](https://github.com/Astraive/Scud/issues) for scoped proposals or documentation corrections. Follow the [issue guide](docs/project/management/issues/issue-structure.md) for triage. Open a [focused PR](docs/project/management/delivery/pull-request-workflow.md) against `main`; include the reason for the change and how it was verified.

Install Rust with rustup; `rust-toolchain.toml` pins the version. This builds `target/debug/scud`, and [Try Scud](docs/try-scud.md) shows what to do with it:

```sh
cargo build --locked --bin scud
```

These are the checks that CI runs on the code:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 -B tests/test_locked_build.py -v
```

Build with `--locked`. A change to `Cargo.lock` belongs in the commit that changes a dependency.

See [local Git checks](.githooks/README.md) for optional hooks and commit examples.

Read the [Code of Conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately using the [security policy](SECURITY.md).
