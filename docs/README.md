# Scud Documentation

Nothing here has been released. The first two pages are about what `main` does. The architecture pages describe the proposed design, which goes further than the code.

- [Try Scud](try-scud.md): from a build to one package of Ubuntu and back
- [Command line reference](reference/command-line.md) for the commands on `main`
- [Support matrix](reference/support-matrix.md): what was tested, where, and what is not supported
- [Reviews of the gates M1 to M5](project/management/delivery/acceptance-gates.md#reviews) by an independent AI agent
- [Environment and Execution Architecture](architecture/environment-architecture.md)
- [Package Management Architecture](architecture/package-management-architecture.md)
- [Proof with existing tools](decisions/scud-lab-001.md): the machine and guest that it uses, and the [receipt](../tests/receipts/scud-proof-001.md) of the approved command-line run. The graphical run has [its own session](decisions/scud-display-001.md) and [receipt](../tests/receipts/scud-feas-003.md). The [M0 decision](decisions/scud-qa-m0.md) says what both show and what they do not.
- [Crate layout decision](decisions/scud-core-001.md)
- [Native adapter decision](decisions/scud-nat-001.md): pacman's command line rather than libalpm
- [Change decision](decisions/scud-nat-005.md): how Scud plans and applies a change with pacman
- [History decision](decisions/scud-txn-001.md): what is recorded about an operation, and what a repeated request does
- [Checkpoint decision](decisions/scud-txn-003.md): what is kept before an update of an environment, and how to go back to it
- [Every root](decisions/scud-txn-006.md): why `scud update --all` is no common transaction, and when it is a success
- [Diagnosis and reports](decisions/scud-txn-007.md): what `scud doctor` finds, and what `scud inspect` leaves out
- [Update decision](decisions/scud-nat-008.md): how Scud updates the whole system, and why never a part of it
- [Catalog decision](decisions/scud-cat-001.md): how Scud trusts and reads the package lists of other distributions
- [Inventory record decision](decisions/scud-nat-004.md)
- [Environment record decision](decisions/scud-root-001.md): IDs, names, generations and storage
- [Container runtime decision](decisions/scud-runtime-001.md): Podman's command line, without root
- [Root bootstrap decision](decisions/scud-root-003.md): approved images and the way to a usable root
- [Root use decision](decisions/scud-root-004.md): how programs run in a root, and when it may be stopped or removed
- [Environment package decision](decisions/scud-root-005.md): how Scud plans and applies a change with APT
- [Export decision](decisions/scud-exp-001.md): who asked for a package, and how the host starts programs of an environment
- [Debian decision](decisions/scud-debian-001.md), [Kali decision](decisions/scud-rolling-001.md): which release, which archive, and until when
- [Fedora decision](decisions/scud-rpm-001.md): how Scud plans and applies a change with DNF and RPM
- [Access decision](decisions/scud-grant-001.md): what an environment can reach of the machine, and which packages belong to the host
- [Receipts](../tests/receipts/README.md): the observations of each run, and the present ID of the commits that they name
- [Naming conventions](standards/naming-conventions.md)
- [Project management](project/management/README.md)
