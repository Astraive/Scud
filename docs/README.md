# Scud Documentation

These specifications describe the proposed Scud design. Commands and capabilities are not yet released.

- [Environment and Execution Architecture](architecture/environment-architecture.md)
- [Package Management Architecture](architecture/package-management-architecture.md)
- [Command line reference](reference/command-line.md) for the commands on `main`
- [Crate layout decision](decisions/scud-core-001.md)
- [Native adapter decision](decisions/scud-nat-001.md): pacman's command line rather than libalpm
- [Change decision](decisions/scud-nat-005.md): how Scud plans and applies a change with pacman
- [Update decision](decisions/scud-nat-008.md): how Scud updates the whole system, and why never a part of it
- [Catalog decision](decisions/scud-cat-001.md): how Scud trusts and reads the package lists of other distributions
- [Inventory record decision](decisions/scud-nat-004.md)
- [Naming conventions](standards/naming-conventions.md)
- [Project management](project/management/README.md)
