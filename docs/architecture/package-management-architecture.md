# Scud — Universal Package Management Architecture

> Planning baseline. Proposed components, workflows, and command examples are not statements of delivered functionality.

> **Project:** Scud | **Product integration:** Ferox | **Status:** Proposed engineering specification | **Revision:** 0.1 · 2026-12-07
>
> Every ecosystem, one package interface, independent dependency ownership.

Scud is Ferox's default package orchestration engine. It provides a consistent package-management experience across native Arch-compatible packages, Ubuntu, Debian, Kali, Fedora and other Linux ecosystems, without requiring incompatible package managers to share one root. This document is an engineering design, not a claim that Scud exists or that every listed backend is already supported. All Scud commands are illustrative until the CLI contract is implemented and tested.

**Companion:** [Environment architecture](environment-architecture.md) · [Scud project](https://github.com/Astraive/Scud) · [Ferox project and vision](https://github.com/Astraive/Ferox) · [Glint project](https://github.com/Astraive/Glint)

## Contents

1. [Product vision and boundaries](#1-product-vision-and-boundaries)
2. [System architecture](#2-system-architecture)
3. [Package ecosystem support](#3-package-ecosystem-support)
4. [Canonical package identity and metadata](#4-canonical-package-identity-and-metadata)
5. [Repositories, discovery and search](#5-repositories-discovery-and-search)
6. [Native-first routing and resolution](#6-native-first-routing-and-resolution)
7. [Dependency ownership and conflicts](#7-dependency-ownership-and-conflicts)
8. [Backend adapter contract](#8-backend-adapter-contract)
9. [Installation and transaction lifecycle](#9-installation-and-transaction-lifecycle)
10. [Native host and foreign package workflows](#10-native-host-and-foreign-package-workflows)
11. [AUR, third-party repositories and source builds](#11-aur-third-party-repositories-and-source-builds)
12. [Portable application backends](#12-portable-application-backends)
13. [Local files and compatibility limits](#13-local-files-and-compatibility-limits)
14. [Updates, rollback and repair](#14-updates-rollback-and-repair)
15. [Removal, ownership and garbage collection](#15-removal-ownership-and-garbage-collection)
16. [Supply-chain security and privileges](#16-supply-chain-security-and-privileges)
17. [State, caches and storage](#17-state-caches-and-storage)
18. [Profile engine integration and ZIP portability](#18-profile-engine-integration-and-zip-portability)
19. [CLI and user experience](#19-cli-and-user-experience)
20. [Rust implementation and project structure](#20-rust-implementation-and-project-structure)
21. [Ferox, Glint and enterprise integration](#21-ferox-glint-and-enterprise-integration)
22. [Testing, observability and performance](#22-testing-observability-and-performance)
23. [Development roadmap and acceptance criteria](#23-development-roadmap-and-acceptance-criteria)
24. [Open decisions and technical references](#24-open-decisions-and-technical-references)

## 1. Product vision and boundaries

The goal is not to replace every Linux package manager. It is to make them usable as components of one package interface. A user should be able to install native software with Scud, explicitly request software from another ecosystem, run a foreign application without manually managing its container, and keep the system up to date with a unified command.

```bash
# Proposed user-facing Scud syntax
scud install rust
scud install arch:hyprland
scud install aur:visual-studio-code-bin
scud install ubuntu:vlc
scud install kali:wireshark
scud install fedora:blender
scud search --all jq
scud update --all
```

The names in these examples demonstrate the routing model; repository availability, version and runtime compatibility must be checked at execution time. The exact command grammar is proposed, not finalized.

| Project | Responsibility |
|---|---|
| Ferox | OS host, installer, hardware and kernel policy, system profiles, system recovery coordination, enterprise provisioning |
| Scud | Package identity, search, repository routing, native solver delegation, environment placement, package lifecycle and exports |
| Glint | Desktop customization, widgets, themes, animations, platform adapters and optional app catalog UI integration |

Scud is a separate Rust project with independent releases. It should be usable on Linux hosts other than Ferox without replacing their native package manager; this standalone portability is a recommended design direction, not yet a separately confirmed support commitment. Ferox profiles remain optional convenience packs, never prerequisites for manual package installs. All 67 profiles can be represented by one generic Ferox engine rather than bespoke package backends.

### Non-negotiable package principles

- A single native authority per host root. Never let APT or DNF overwrite a Pacman-managed host filesystem by default.
- Foreign package dependencies resolve within the matching distro/release/architecture and trusted repository set.
- Native packages and host-native runtime integrations are preferred when compatible; explicit source requests retain their identity.
- Native tools remain supported. Scud reconciles its state with package-manager inventories instead of treating its own database as the sole truth.
- No forced containers for host-native applications, no mandatory account/telemetry, no global PATH/LD_LIBRARY_PATH tricks, no silent privilege escalations.
- Do not claim universal package compatibility. Distinguish searchable, installable, verified runnable and unsupported packages.
- All mutations have a preview, authorization, durable state and a repair/recovery strategy appropriate to their backend.
- Foreign package execution policy is specified in [Environment architecture](environment-architecture.md); a package and its runtime are distinct concepts.

## 2. System architecture

```mermaid
flowchart TD
  UI[scud CLI / TUI / API / software center] --> CORE[Scud core and request policy]
  CORE --> CAT[Catalog and normalized metadata]
  CORE --> RES[Source and placement resolver]
  CAT --> IDX[Repository adapters and index cache]
  RES --> ENV[Environment manager]
  RES --> SOL[Native dependency solver adapters]
  RES --> PLAN[Transaction plan]
  SOL --> PLAN
  ENV --> PLAN
  PLAN --> AUTH[Authorization and trust checks]
  AUTH --> TX[Transaction coordinator]
  TX --> H[Native package manager]
  TX --> U[APT inside Ubuntu / Debian / Kali roots]
  TX --> F[DNF inside Fedora root]
  TX --> O[Other native or portable backends]
  TX --> ST[Journal / receipts / ownership state]
  TX --> EX[CLI and desktop exports]
  TX --> RC[Recovery integration]
  EX --> L[Launch through native or foreign runtime]
```

The catalog is a discovery layer, not an authoritative solver for every ecosystem. The resolver chooses a source, target environment, and policy; each native backend resolves package dependencies using its own version semantics and metadata. The coordinator combines the resulting plans and tracks outcomes across environments. A single user command can generate multiple transactions, but their effects are not magically atomic across roots, services, or external systems.

### Component responsibilities

| Subsystem | Owns | Does not own |
|---|---|---|
| Catalog/index | Normalized searchable metadata and refresh timestamps | Final dependency truth |
| Source policy | Repository trust, preference, pinning, explicit selectors | Unilateral trust overrides |
| Resolver | Candidate ranking, environment placement, plan composition | Reimplementing all package dependency semantics |
| Adapter | Ecosystem-native querying, solve and execution | Mutating unrelated roots |
| Runtime manager | Environment lifecycle, execution, mounts, capability policy | Ferox kernel policy |
| Transaction engine | Locking, authorization, journal, checkpoints, results | Promising atomicity on unsupported backends |
| Ownership tracker | User/profile/project intents and reconciled dependencies | Replacing native package database |
| Export manager | Managed binary aliases, desktop entries and catalog records | Overwriting unmanaged applications |
| Trust manager | Key and artifact policy, verification, review gates | Guaranteeing signed software is harmless |
| Recovery interface | Per-backend recovery methods and Ferox coordination | Automatic reversal of all data migrations |

## 3. Package ecosystem support

| Source family | Examples | Format / mechanism | Initial execution strategy |
|---|---|---|---|
| Ferox | Core, extra, internal repositories | Arch-compatible native packages if Arch foundation selected | Native host |
| Arch | Official repos, optional testing/multilib according to policy | `.pkg.tar.zst` / pacman / libalpm | Native on compatible Arch host; separate Arch root otherwise |
| AUR | User-contributed PKGBUILDs | Build recipes -> native package artifacts | Clean build worker, then target Arch root |
| BlackArch | Arch-based security package repository | Pacman packages | Explicit opt-in, compatible dedicated Arch root preferred initially |
| Debian | Stable/testing/unstable | `.deb` / APT + dpkg | Release-specific foreign root |
| Ubuntu | Official repositories, optional PPAs | `.deb` / APT + dpkg | Separate Ubuntu root |
| Kali | Kali rolling or supported release | `.deb` / APT + dpkg | Separate Kali root; never add Kali repos to Ubuntu |
| Fedora | Fedora repositories, optional COPR | `.rpm` / DNF + RPM | Fedora root |
| openSUSE | Leap/Tumbleweed, optional OBS projects | `.rpm` / Zypper + RPM | Separate openSUSE root |
| Alpine | Main/community | `.apk` / apk | Alpine root (musl compatibility) |
| Gentoo | Ebuilds and binary packages | Portage | Dedicated supported root/build workers |
| Void | XBPS repositories | `.xbps` / xbps | Compatible Void root |
| Nix | Nixpkgs / configured flake inputs | Derivations and store paths | Native Nix mechanism or separately configured root |
| Flatpak | Flathub / configured remotes | Flatpak refs, OSTree/runtimes | Flatpak backend |
| AppImage | Verified publisher releases | Portable executable image | Managed local artifact and launcher |
| Source | Git/tag/archive/verified upstream source | Build recipe and output artifacts | Isolated build + supported installation target |

Architecture and distribution support are a matrix, not one boolean. Initial target: native Arch-compatible host (if Ferox chooses Arch), x86_64 Ubuntu, Debian, Fedora and Kali. Implement adapters incrementally. Do not advertise a source as generally supported before its repository authentication, package lifecycle, recovery and execution tests pass. AArch64 and other architectures require separate image and package coverage; emulation is not a default requirement.

### Source family is not package format

`.deb` is a format, not a distribution. Debian, Ubuntu and Kali may have conflicting package versions, dependency names, release metadata and policies. Likewise an RPM intended for Fedora is not automatically supported by openSUSE. Source identity must include distribution and release, not merely extension. Fedora DNF generations may vary by release; use a per-image capability probe instead of assuming one library ABI.

## 4. Canonical package identity and metadata

A package name alone is not unique. `python`, `python3`, and a Flatpak application ID can describe different artifacts. The same version string can mean different things in Arch, Debian and RPM. Model normalized identity and native metadata separately.

| Field | Meaning |
|---|---|
| `source_id` | Stable configured source identifier, e.g. ubuntu-official-24.04 |
| `ecosystem` | Native backend family (alpm, apt, rpm/dnf, flatpak, etc.) |
| `distribution` / `release` | Userland compatibility target |
| `repository` | Channel/component/remote that owns metadata |
| `name` | Native package name or application ID |
| `version_raw` | Full native version, including epoch and release where applicable |
| `arch` | Native architecture and normalized CPU compatibility |
| `artifact_digest` | Digest of exact downloaded artifact when known |
| `provenance` | Trust and publisher information, recipe revision, signatures |
| `installed_env_id` | Target root when installed; absent for catalog entries |
| `kind` | Binary, source recipe, runtime, library, app, metapackage, etc. |

Example serialized package key (illustrative; actual values resolved from upstream):

```json
{
  "source_id": "ubuntu-official-24.04",
  "ecosystem": "apt",
  "distribution": "ubuntu",
  "release": "24.04",
  "repository": "main",
  "name": "jq",
  "version_raw": "<native version>",
  "arch": "amd64"
}
```

Search may present a canonical application concept such as `VLC` and group candidates, but the install plan must use concrete native package identities. Application grouping requires curated aliases, verified AppStream metadata or matching upstream identity, not a blind equality of package names. Never collapse packages across distributions simply because they share a name. Version comparisons must call the backend comparator (Debian epoch/version/revision, RPM EVR, Arch epoch/pkgver/pkgrel, etc.); no generic SemVer parsing for distro packages.

### Normalized metadata

Expose display name, summary, description, license information where known, homepage, maintainer/publisher, source URL, download size, installed size estimate, native dependencies/provides/conflicts, supported architectures, trust classification, desktop metadata, package kind, vulnerability status where authoritative, and last successful refresh. Preserve native raw fields with schema version and adapter attribution. Missing values remain unknown, not fabricated. License fields are advisory until verified; a repository license does not necessarily cover redistributing all artifacts.

## 5. Repositories, discovery and search

A repository descriptor ties a backend to a distribution/release and trust policy. It is not a generic URL that any package manager can consume.

```toml
# Proposed Scud configuration; actual URLs/keys are resolved from approved upstream config.
schema = 1

[[sources]]
id = "ubuntu-official-24.04"
ecosystem = "apt"
distribution = "ubuntu"
release = "24.04"
trust = "official"
enabled = true

[[sources]]
id = "fedora-official"
ecosystem = "dnf"
distribution = "fedora"
release = "configured-supported-release"
trust = "official"
enabled = true

[policy]
prefer_native = true
allow_third_party = false
allow_unsigned = false
```

Repository operations include list, add, inspect, disable, refresh, remove, key rotation and mirror selection. Adding a third-party source requires source-specific compatibility and trust approval. A user's preference may enable AUR, PPA, COPR or community sources without enabling every other untrusted repository. System-scope changes require authorization. Keep keys and package databases scoped to their root/backend. Preserve the backend's signature and expiry checks; do not substitute a generic TLS download for native authentication.

### Search architecture

Use an SQLite normalized catalog (FTS if useful) for local search, with adapters that fetch or query repository metadata. Native metadata remains authoritative and is refreshed according to each backend's consistency policy. Parallelize read-only searches with bounded concurrency; cache results and show staleness. Avoid provisioning a heavyweight runtime merely to display a catalog if an authenticated metadata query suffices. Some repositories may require the backend's native tools or environment even for a full solve. In offline mode, search cached data, flag freshness, and do not claim missing packages are available.

```bash
scud search jq --all
scud search --source ubuntu jq
scud info fedora:jq
scud sources list
scud sources refresh --source ubuntu-official-24.04
```

Illustrative search response:

| Source | Package | Placement | Status |
|---|---|---|---|
| Native Arch | jq | host | Candidate; solver check needed |
| Ubuntu | jq | Ubuntu root | Candidate; environment may need creation |
| Fedora | jq | Fedora root | Candidate; environment may need creation |
| Kali | jq | Kali root | Candidate; separate rolling root |

Do not imply identical version or availability for these rows without querying actual repositories. Search should show multiple sources, native preference, environment existence, trust class and install constraints. A GUI software center uses the same API and does not implement a second solver.

### Index refresh and rolling-release consistency

Read-only metadata refresh and host package database synchronization are different operations. For Arch-derived hosts, never perform a partial upgrade by refreshing the live Pacman database and selectively installing a package against an outdated host. Use safe separate metadata queries for discovery or a coherent full system upgrade when synchronization is required. Coordinate with Ferox's release snapshots if using curated repos. Other adapters preserve their own update policies, pinning, holds and release lifecycle rules.

## 6. Native-first routing and resolution

```mermaid
flowchart TD
  A[Install request] --> B{Explicit source or env?}
  B -->|Yes| C[Honor concrete source / env]
  B -->|No| D[Rank trusted compatible native candidates first]
  C --> E{Host-only package?}
  D --> E
  E -->|Yes| H[Native-compatible adapter or reject]
  E -->|No| I{Compatible existing environment?}
  I -->|Yes| J[Native backend solve in target]
  I -->|No| K[Propose suitable new root / portable backend]
  K --> J
  H --> J
  J --> L{Dependency and policy constraints satisfiable?}
  L -->|Yes| M[Produce transaction plan and preview]
  L -->|No| N[Explain conflict and offer alternatives]
```

Resolution operates in two layers:

1. **Global orchestration** decides desired application/source, target root, constraints, trust, runtime class and cross-environment ownership. It cannot treat a dependency in one root as satisfying another root's solver.
2. **Native solve** computes the valid packages, versions, providers, conflicts, removals and upgrades for that root using its package manager. Do not replace APT/DNF/libalpm with one fragile universal SAT solver that misses native semantics. A future solver may optimize global placement, but final execution must obey native rules.

Candidate ranking for unqualified requests: existing compatible installation; explicit user source preference; trusted native repository; trusted portable or foreign alternatives based on policy. Avoid hidden fallback to a new trust domain. Exact source selection is a contract. `scud install ubuntu:vlc` must not silently install Arch VLC simply because it is easier. If more than one Ubuntu environment is viable, show selected environment and allow override.

### Conflict categories

| Conflict | Example | Resolution |
|---|---|---|
| Package ABI | Two root packages need incompatible library versions | Keep distinct environments or select compatible versions |
| Native dependency | Removing a required provider breaks another package | Native solver rejects or proposes explicit alternative |
| Source | Package from unapproved third-party repo | Request trust approval or refuse |
| Architecture | x86_64 package on unsupported aarch64 host | Reject or explicit supported emulation |
| Host-global | Two incompatible kernel policies | Ferox asks user to select one; not solved by installing a package twice |
| Service port | Two databases request same host port | Assign separate ports or disable one service |
| Export | Native `jq` and foreign `jq` claim command name | Preserve native; qualified alias unless approved override |
| Hardware | CUDA package requires unavailable compatible GPU/driver | Report limitation; CPU fallback only if supported |
| License | Proprietary package not distributable in offline archive | Require separate acquisition/approval |

Installing every Ferox profile means making their capabilities available, not activating mutually exclusive system settings. Scud returns explicit conflicts to Ferox instead of forcing a compromised host state.

## 7. Dependency ownership and conflicts

Scud stores *intent ownership*, while native package databases store actual installed package inventory and package-level dependencies. Intent can originate from manual Scud installs, Ferox profiles, project environments, direct native manager installs or required platform components. Native installed reasons (explicit vs dependency) remain important. Do not erase native explicit installs merely because Scud did not record them.

```mermaid
flowchart LR
  M[Manual request] --> G[Git / native root]
  P1[Full-stack profile] --> G
  P2[DevOps profile] --> G
  P1 --> D[Docker / native root]
  P2 --> D
  P3[AI profile] --> D
  P1 --> N[Node.js / native root]
  P3 --> PY[Python / AI environment]
  P4[Cyber profile] --> PK[Python / Kali environment]
```

Example ownership:

| Concrete instance | Request owners | Outcome when Full-stack removed |
|---|---|---|
| Native Git | manual, Full-stack, DevOps | Retain |
| Native Docker | Full-stack, DevOps, AI | Retain |
| Native Node.js | Full-stack only | Eligible for native solver-checked removal |
| Python in AI root | AI | Retain |
| Python in Kali root | Cyber | Retain; not equivalent to AI Python |

Deduplication is limited to compatible concrete package instances in the same environment or exact immutable cached blobs. Separate roots can share content-addressed image layers, but cannot satisfy each other's dependency databases. A package has a dependency graph, not merely a scalar reference count. Garbage collection starts from manual/explicit and profile/project intents, protected packages and running workloads; native solver verifies removal and transitive dependency effects. If ownership is ambiguous or direct native changes are detected, default to retaining and explaining the package.

## 8. Backend adapter contract

Rust core defines typed requests, plans and receipts. Adapters isolate ecosystem details, support explicit environment scope and report capabilities. Some backends offer library transaction APIs; others require CLI subprocesses or structured service APIs. Avoid parsing localized terminal output unless there is no supported machine-readable alternative; set a known locale, use tested parsers, validate versions and fail closed on unexpected output.

```rust
// Illustrative design types, not compilable production code.
pub trait PackageBackend: Send + Sync {
    fn capabilities(&self, target: &Target) -> Result<BackendCapabilities>;
    fn inventory(&self, target: &Target) -> Result<Inventory>;
    fn search(&self, query: &SearchQuery) -> Result<Vec<PackageCandidate>>;
    fn resolve(&self, target: &Target, request: &PackageRequest)
        -> Result<NativePlan>;
    fn fetch_and_verify(&self, plan: &NativePlan)
        -> Result<VerifiedArtifacts>;
    fn apply(&self, target: &Target, plan: &NativePlan,
        artifacts: &VerifiedArtifacts) -> Result<BackendReceipt>;
    fn reconcile(&self, target: &Target) -> Result<Inventory>;
}
```

Actual asynchronous methods, progress events, cancellation, privilege handles and error types will be finalized with implementation. `Target` must bind environment ID, generation, backend and authority; it is not an arbitrary user-supplied filesystem path. A `NativePlan` includes a fingerprint of input inventory/repository state and concrete artifacts. Revalidate before mutation. Some backends cannot completely reproduce a dry-run plan if repo state changes; either freeze the inputs or abort/replan if results differ.

| Capability | Example questions |
|---|---|
| Search and info | Can metadata be queried without bootstrapping? |
| Solve | Is a dry-run or native transaction preparation supported? |
| Download/verify | Can exact artifacts be staged and authenticated? |
| Mutate | Which operations require privilege and native locks? |
| Inventory | Can explicit/dependency install reasons be obtained? |
| Recovery | Snapshot, generation, native history or repair only? |
| Export | Which packages expose executables/desktop entries? |
| Offline | Can a locked plan be completed from verified local artifacts? |

### Adapter implementation choices

| Adapter | Recommended starting mechanism |
|---|---|
| Pacman / alpm | Rust libalpm binding or tightly controlled Pacman CLI, native transaction locks |
| APT/dpkg | Native tools inside Debian-family target; structured queries and validated simulated plans |
| DNF/RPM | Native DNF version supported by target; RPM inventory, evaluate libdnf bindings later |
| Zypper | Native Zypper/RPM in openSUSE root |
| apk / xbps / Portage | Native tools in matching roots; account for source builds and variant libraries |
| Flatpak | CLI or supported libflatpak API |
| Nix | Native CLI/profile/store semantics; no direct manipulation of Nix store files |
| AppImage | Verified artifact storage and explicit launcher; no native dependency solver claim |

libalpm supports preparing and committing a transaction; Scud must respect its locking and errors. For APT, authenticate the release/index chain and artifact hashes rather than claiming every `.deb` has its own publisher signature. For RPM, enforce relevant repository and package signature policies. Never disable native verification to make installation succeed.

## 9. Installation and transaction lifecycle

```mermaid
sequenceDiagram
    participant U as User / Ferox profile
    participant S as Scud core
    participant R as Repository catalog
    participant E as Environment manager
    participant B as Native adapter
    participant J as Durable journal
    U->>S: Install ubuntu:jq
    S->>R: Find concrete candidate and verify source policy
    S->>E: Find compatible root or propose bootstrap
    E-->>S: Target identity and capabilities
    S->>B: Resolve native dependency plan
    B-->>S: Packages, versions, changes, limitations
    S-->>U: Preview plan and permissions
    U->>S: Authorize
    S->>J: Record intent; acquire target locks
    S->>B: Revalidate, fetch and verify
    S->>E: Prepare checkpoint if supported
    S->>B: Apply inside target root
    B-->>S: Native receipt and inventory
    S->>S: Reconcile owners and validate exports
    S->>J: Commit outcome and recovery reference
    S-->>U: Success / partial / needs repair receipt
```

### Plan structure

| Section | Required information |
|---|---|
| Request | User, scope, source, target, desired operation, constraints |
| Resolution | Candidate identity, environment choice/reason, native solver plan |
| Changes | Install, upgrade, downgrade, remove, rebuild, environment create |
| Trust | Source class, signature verification requirements, recipe review |
| Impact | Estimated downloads and disk use, services, restart/reboot, config changes |
| Authorization | Required privilege and permission changes |
| Recovery | Supported checkpoint, limitations and data exclusions |
| Exports | New/removed CLI aliases and desktop entries, collision decisions |

The preview must distinguish estimates from known sizes. Never report success after only downloading artifacts. A completed transaction is validated against the native database and expected effects. If export fails after installation, record `installed/export pending` rather than pretending installation never happened. If native apply fails midway, record observed package changes and require repair/recovery. Do not repeat a mutation blindly after an uncertain outcome.

### Durable state machine

```mermaid
stateDiagram-v2
    [*] --> Planning
    Planning --> Planned
    Planned --> Authorized
    Authorized --> Locked
    Locked --> Verified
    Verified --> Checkpointed
    Checkpointed --> Applying
    Applying --> Validating
    Validating --> Committed: success
    Applying --> NeedsRepair: interrupted / partial
    Validating --> NeedsRepair: failed validation
    NeedsRepair --> Reconciled: inventory recovered
    NeedsRepair --> Restored: supported recovery
    Planning --> Rejected: conflict
    Planned --> Cancelled: before apply
```

Record transaction IDs before irreversible actions. Lock each target in deterministic order for multi-root requests; delegate native package locks and never bypass them. Read-only catalog requests may execute concurrently. Cancellation before mutation is straightforward; during native operations, use supported interruption mechanisms and reconcile afterward. Journal writes must be durable enough to resume inspection after process termination or power loss. Recovery availability is a capability, not assumed.

## 10. Native host and foreign package workflows

### A. Native Arch-compatible install

```bash
scud install arch:git
```

Scud maps the request to the current host's compatible official repository, delegates dependency resolution and mutation to Pacman/libalpm under normal authorization, records ownership, and preserves native files and package database conventions. Host upgrades must use Ferox's coherent repository snapshot or appropriate full-upgrade semantics. Direct native `pacman` commands remain supported; reconcile after external mutations. A host package requiring kernel/boot changes invokes Ferox recovery coordination.

### B. Ubuntu and Debian packages

```bash
scud install ubuntu:vlc
scud install debian:nginx
```

Ubuntu and Debian use distinct roots even though both use APT. Scud provisions an official, trusted release root only if needed, initializes native repo metadata and package tools, solves with APT/dpkg, verifies the signed repository chain, and installs inside that root. VLC can receive a desktop export; Nginx needs explicit service configuration and approved port/volume settings. Do not auto-start every installed service. Do not add foreign `.deb` dependencies to host Pacman.

### C. Kali packages

```bash
scud install kali:wireshark
```

Kali uses its own distribution environment and repository policy. Scud routes packages to Kali rather than merging Kali repos into Ubuntu/Debian. Package availability is separate from hardware privileges; network capture or wireless tools may require explicit authorized device/capability access. Default to least privilege, report limits and prefer isolated labs for high-risk research. No automatic host-wide permission changes for cybersecurity profiles.

### D. Fedora packages

```bash
scud install fedora:blender
scud install fedora:jq
```

Scud resolves the selected supported Fedora release and creates or reuses its DNF/RPM environment. A Fedora package's dependency libraries remain in Fedora's root. Blender desktop integration requires the appropriate display, GPU and audio capabilities; jq needs only basic execution and file/IO handling. The same DNF backend cannot assume that every RPM from every release or third-party repo works in that root.

### E. Foreign application launching

After a successful install, Scud can generate a validated export to a native command or desktop launcher. A shell wrapper conceptually uses `scud exec <environment> -- /usr/bin/<app> "$@"`. Real exports bind stable environment IDs, validated entrypoints and current committed generation. Do not overwrite existing commands. Application execution, permissions, mounts, GPU and XDG details are in [Environment architecture](environment-architecture.md).

```text
Native Git  -> /usr/bin/git -> host libraries -> Linux kernel
Ubuntu VLC  -> Scud export -> Ubuntu root -> Ubuntu libraries -> same kernel
Fedora jq   -> Scud export -> Fedora root -> Fedora libraries -> same kernel
```

## 11. AUR, third-party repositories and source builds

AUR is not a normal binary repository. It distributes community build recipes, and their contents may change or run arbitrary build commands. Scud must not blindly execute a PKGBUILD as root. AUR support requires explicit trust policy, review, source integrity verification where provided, a clean target-compatible build environment, build-dependency resolution, artifact inspection and recorded recipe commit. A clean chroot/build worker improves reproducibility but is not by itself a security boundary. Use stronger isolation as needed and never forward secrets into untrusted builds.

```mermaid
flowchart TD
  A[Requested AUR package] --> B[Fetch recipe revision and metadata]
  B --> C[Present recipe diff and trust review]
  C --> D[Prepare clean build environment]
  D --> E[Resolve build dependencies in matching target]
  E --> F[Verify sources and build as non-root]
  F --> G[Inspect package artifact and record provenance]
  G --> H[Install through target native manager]
  H --> I[Receipt and ownership tracking]
```

Support split packages, source checksums, upstream signing if available, build logs, resource limits, build caching keyed by recipe and target, and rebuilds after ABI changes. Do not claim AUR package availability guarantees build success. Warn about missing dependencies, proprietary inputs, licenses and unsafe recipes. Native Arch host installation requires a compatible artifact built against the host's coherent release snapshot. If Ferox is not Arch-based, AUR builds must target an isolated Arch environment unless explicitly ported and maintained.

### Third-party sources

| Source | Policy |
|---|---|
| PPAs | Ubuntu release match; scoped trust/key, explicit opt-in |
| COPR | Fedora release/arch match; explicit source and trust review |
| OBS | Match intended openSUSE target; inspect project origin |
| BlackArch | Arch-compatible repository, opt-in; prefer dedicated compatible root until validated |
| Custom mirrors | Preserve repository signing and metadata integrity |
| Private repository | Auth securely; never leak tokens into logs or portable manifests |
| Git/source | Pin revision and source digest, review build recipe, build isolated |

A source build should output an artifact that a supported backend can own, or an explicitly tracked portable artifact. Avoid uncontrolled `make install` to host `/usr/local` as a default, because ownership and removal become unreliable. Build scripts never gain host root simply because they were requested through Scud.

## 12. Portable application backends

Portable ecosystems have different semantics. Scud unifies discovery and lifecycle UX, not their internal stores or security models.

| Backend | Identity | Installation | Isolation / update implications |
|---|---|---|---|
| Flatpak | Remote, app ID, branch, architecture, commit | Native Flatpak installation scope | Runtime and permissions managed by Flatpak; use portals where possible |
| Nix | Flake/input revision, derivation/output path, profile generation | Native Nix store/profile | Store isolation and generation semantics; not an automatic sandbox for executed apps |
| AppImage | Publisher, version, artifact digest | Verified local executable managed in Scud storage | No inherent sandbox guarantee; update behavior publisher-specific |
| Source-built portable | Build recipe, target, output digest | Managed output or native artifact | Explicit ownership and execution policy |

```bash
scud install flatpak:org.blender.Blender
scud install nix:nodejs
scud install ./SomeApp.AppImage
```

Flatpak exports are normally handled by its own integration. Avoid duplicating or overwriting its `.desktop` files. Nix package identity depends on the selected inputs and installation mode; do not delete store objects manually or assume `nix profile` generation rollback restores unrelated data. AppImages can need FUSE or alternative launch methods depending on host and artifact. Do not execute an unknown AppImage to inspect its identity. Verify provenance, avoid setuid, and offer explicit runtime isolation where feasible. Unsupported updates should be reported, not guessed.

## 13. Local files and compatibility limits

Scud should recognize supported local package files and ask for a target if their origin is ambiguous. Extension alone does not establish distribution, release, architecture or trust. Inspect metadata and verify provenance without executing maintainer scripts. `.deb` and `.rpm` install into explicitly compatible roots, never directly into the host merely because a file is provided.

```bash
# Illustrative syntax
scud install ./example.deb --env ubuntu-dev
scud install ./example.rpm --env fedora-dev
scud install ./example.pkg.tar.zst --env arch-build
```

| Package type | Support expectation |
|---|---|
| CLI binary | Generally feasible in matching root |
| GUI app | Requires supported desktop and hardware bridge |
| Library/SDK | Available to processes in matching environment, not arbitrary host programs |
| Service | Requires controlled service lifecycle and persistent data integration |
| Driver / kernel module | Host-native package or VM guest kernel, never imported into host from foreign root |
| Init system / bootloader | Host-owned; separate guest OS if needed |
| Compositor/login manager | Prefer native host; no universal foreign integration guarantee |
| Package with unsupported maintainer script assumptions | Report limitation, repair or choose compatible alternative |

Blind `.deb`/`.rpm` conversion to Arch packages is excluded as a default solution. A deliberate native port requires maintaining a new package recipe, rebuilding against host dependencies, managing ownership, testing compatibility and respecting licensing. Deep Bedrock-style strata integration is a potential future research project only if simpler OCI isolation fails important user needs.

## 14. Updates, rollback and repair

```bash
scud update --all
scud update --env ubuntu-dev
scud update --dry-run
scud history
scud rollback <transaction-id>
scud doctor
```

An update operation discovers applicable roots and backends, computes coherent independent plans, previews changes and restart/reboot requirements, verifies artifacts, applies under locks, and reports per-target results. Host updates are coordinated with Ferox's boot/recovery mechanism; foreign roots use their own supported checkpoints. A failed Ubuntu update should not silently mark Fedora or host transactions as failed or successful. `--all` is an orchestration convenience, not a guarantee of all-or-nothing cross-root commits.

| Backend | Update strategy | Recovery strategy |
|---|---|---|
| Arch host | Full coherent upgrade or curated consistent snapshot | Ferox system recovery, coordinated native DB/root/boot state |
| Ubuntu/Debian/Kali | Native release-appropriate upgrade, respect pins/holds | Consistent foreign root checkpoint or backend repair |
| Fedora/openSUSE | Native release-appropriate transactions | Supported environment snapshot or repair; history alone not universal rollback |
| Nix | Native profile/generation update | Native generation semantics, data excluded |
| Flatpak | Native remote/ref updates | Supported commit/revision rollback subject to availability |
| AppImage | Verified publisher artifact replacement | Retain old managed artifact where permitted |

Never use Arch partial upgrades, force removal of required packages, or bypass signature checks to make an update appear successful. Detect unsupported/EOL sources and notify users; do not silently change release tracks. Prompt for intentional distro release migrations and ensure enough space, backups and tested recovery. Ferox future enterprise channel needs maintained coherent repositories and security response, not merely an LTS kernel.

### Repair and external modifications

Native tools may modify package state without Scud. On subsequent operations, compare native inventories and state fingerprints, reconcile ownership, mark unmanaged installs and detect removed packages or invalid exports. Offer `scud doctor` and `scud repair` with explicit backend diagnostics and safe repair plans. Respect native locks, check interrupted package configuration, report conflicting files and retain personal data. Never assume that removing a lock file is safe; verify the owning process and native recovery guidance.

### Recovery guarantees

Btrfs or other snapshots are backend-dependent; snapshots are not recursive, and separate `/boot`/EFI partitions, volumes, native package DBs and foreign roots need explicit coordination. If the selected root cannot be restored transactionally, say so before mutation. Root restoration does not necessarily reverse database migrations, external network effects or modified mounted project files. Maintain receipts and an independent backup strategy for persistent data.

## 15. Removal, ownership and garbage collection

```mermaid
flowchart TD
  A[Remove package or Ferox profile intent] --> B[Inspect manual/profile/project owners]
  B --> C{Any owner or protected status?}
  C -->|Yes| D[Detach requested intent; retain package]
  C -->|No| E[Ask native solver for removal plan]
  E --> F{Would break required software?}
  F -->|Yes| G[Keep and explain dependencies]
  F -->|No| H[Preview package and export removal]
  H --> I[Remove only after approval]
  I --> J[Reconcile inventory and aliases]
  J --> K[Retain persistent data by default]
```

A user can explicitly remove a package even if a profile previously requested it, but Scud/Ferox must explain the resulting profile drift and dependency consequences, not silently reinstall it on every invocation. Offer profile repair/reapply as a separate explicit operation. Removing a profile should not remove packages still required by other profiles or manually installed by the user. Native dependency closure is authoritative for shared library removals. Protected host-critical packages require stronger policy/confirmation.

Garbage collect unreferenced downloaded blobs, old build caches and unused environments according to configurable retention. Never garbage collect active environments, locked artifacts needed for promised offline restore, user-owned service volumes or unmanaged files. Show reclaimable unique bytes rather than adding duplicate shared-layer sizes. Provide preview and separate destructive data purge operations with clear scope.

## 16. Supply-chain security and privileges

Scud becomes a trust broker across ecosystems. It must not weaken the security properties of native package managers. The security of a multi-distro workstation depends on the sources it trusts, the code it runs and the boundaries between environments.

| Trust object | Verification / handling |
|---|---|
| OCI image | Resolve immutable digest, authenticate trusted publisher/registry policy separately |
| Arch repo package | Pacman signature/keyring policy and coherent repo state |
| APT repo | Authenticated Release/InRelease metadata and package hashes; native expiry/keys |
| RPM ecosystem | Backend-specific repo/package signature policy |
| AUR / source | Recipe diff, pinned source revision, checksums/signatures where available, isolated build |
| Flatpak / Nix | Preserve native remote/input/store trust mechanisms |
| AppImage | Publisher verification/checksum where available; report unknown provenance |
| Profile ZIP | Schema, safe extraction, integrity and optional trusted signature; preview permissions |

Signed or checksum-verified content can still contain bugs or malicious code. Signatures authenticate a source under a trust policy; digests identify bytes. Never claim verification alone establishes harmlessness. Reject insecure repository downgrade and invalid signature failures by default. Handle key rotation transparently with audited trusted updates. Do not share a broad keyring between unrelated roots.

### Privilege model

```mermaid
flowchart LR
  U[Unprivileged CLI / UI] --> P[Typed request + preview]
  P --> R[User-scope rootless runtime]
  P --> A[Authorization broker / Polkit]
  A --> H[Minimal privileged host executor]
  H --> N[Native package manager]
  R --> F[Foreign root package manager]
  R --> J[Per-user journal]
  H --> S[System journal]
```

User-scope foreign packages should install with rootless execution where feasible. Administrative privileges inside a rootless namespace are not host root. Native host modifications require explicit authorization and use a minimal typed executor; no arbitrary shell or arbitrary host path through IPC. Validate environment ownership and target roots, prevent symlink/path races, use bounded input sizes, structured subprocess args and allowlisted environment variables. Avoid leaking credentials, keys or tokens through logs or exported manifests. Host service installation remains opt-in. Privileged native package scripts inherently carry host trust, so only run them under the approved native package policy.

For high-risk binaries and malware analysis, use dedicated VM isolation with restricted sharing/network controls. Shared-kernel roots, especially trusted desktop integration with home and display access, are not equivalent to VMs. Refer to [Environment architecture](environment-architecture.md) for threat model and runtime permission classes.

### Security maintenance and audit

Track source/release lifecycle, verified advisories, package versions, source provenance, transaction logs and signed policy changes. Optionally generate SBOMs using accurate native identities and versions. CVE matching across distributions must account for backported fixes; raw upstream version comparison can be misleading. Audit and vulnerability reports must indicate coverage and unknowns. Enterprise claims require documented update ownership, response processes, reproducible artifacts and tested recovery.

## 17. State, caches and storage

Scud state is separate from native package-manager authority. Proposed SQLite logical tables:

| Table | Key fields |
|---|---|
| `sources` | id, ecosystem, distro, release, trust policy, metadata revision |
| `environments` | id, scope, distro, release, arch, backend, generation, state |
| `candidates` | source, native identity/version, metadata revision, digest |
| `installed_instances` | environment, native package identity, version, inventory revision |
| `intents` | id, kind (manual/profile/project/platform), requested constraint |
| `intent_bindings` | intent id, concrete installed instance or environment |
| `transactions` | id, target(s), state, plan hash, timestamps, outcome |
| `receipts` | native observations, checkpoint references, exports, error categories |
| `exports` | owner instance/env, alias/desktop id, managed path, generation |
| `artifacts` | digest, source trust context, size, cache location, retention |

Use foreign keys, explicit migration versioning, transactional state writes and backups for metadata. Do not allow the normalized DB to drift into claiming packages that a native inventory no longer contains. Reconcile external changes, including native package installation reasons. Journal records and backend inventory are separate so a failed apply can still be inspected after a crash.

```text
/etc/scud/                     # system defaults and policy
/var/lib/scud/                 # system scope metadata and receipts
/var/cache/scud/               # system scope verified artifacts
$XDG_CONFIG_HOME/scud/         # user settings
$XDG_DATA_HOME/scud/           # user catalog and environment metadata
$XDG_STATE_HOME/scud/          # user journal and logs
$XDG_CACHE_HOME/scud/          # user artifacts and metadata cache
```

Use backend-managed storage for Podman roots, Nix store and Flatpak; never manage their private data structures directly. Cache immutable verified artifacts by digest plus trust/source context where appropriate. Do not share writable library files across roots. Apply quotas, eviction and offline pinning. Store private repository credentials in a supported secure mechanism and keep references (not plaintext) in manifests. Honor XDG overrides and multi-user separation. Maintain cache integrity after interrupted downloads; atomic temporary-file rename is appropriate for completed validated blobs.

## 18. Profile engine integration and ZIP portability

Ferox owns profiles. Scud supplies package resolution, native/foreign placement, dependency ownership, locks and transactions. This distinction is critical: profiles are optional convenience packs, while manual package installs remain unrestricted. Ferox retains all 67 official profiles, with one generic manifest-driven engine. Do not create a container or enable every service merely because a profile is installed.

```toml
# Illustrative Ferox profile manifest, consumed via versioned Scud API
[profile]
id = "systems"
name = "Systems Programming"
version = "1.0.0"
category = "development"

[packages]
required = ["git", "gcc", "clang", "cmake"]
optional = ["gdb", "valgrind", "neovim"]

[policy]
prefer_native = true
enable_services = false
overwrite_configs = false
```

```mermaid
flowchart TD
    P[Selected Ferox profiles] --> M[Merge profile requirements]
    M --> S[Scud resolve package intents]
    S --> E[Environment placement and native solves]
    E --> C{Conflicts or unsupported constraints?}
    C -->|Yes| R[Explain / user selects alternatives]
    R --> S
    C -->|No| V[Combined preview and authorization]
    V --> T[Scud package transactions]
    T --> F[Ferox approved system configuration]
    F --> O[Ownership and profile receipt]
```

Ferox must support `.zip` export/import for one, selected or all profiles. Scud should export concrete package locks and environment manifests as inputs. A declarative profile is not identical to a complete system backup. Reproducibility requires artifact availability, trusted source metadata, platform capabilities and compatible release snapshots.

```bash
ferox profile export fullstack -o fullstack.zip
ferox profile export fullstack cyber ai -o developer.zip
ferox profile export --all -o workstation.zip
ferox profile import ./workstation.zip --dry-run
ferox profile import ./workstation.zip
```

Proposed archive layout:

```text
workstation.zip
├── manifest.toml
├── profiles/
├── environments/
├── locks/
│   ├── packages.lock
│   └── environments.lock
├── config/                    # explicit approved configuration, not raw home dump
├── assets/                    # optional redistributable assets
├── artifacts/                 # optional offline verified redistributable packages/images
└── checksums.sha256
```

An online archive may contain only manifests/locks and resolve/download missing artifacts on import. Offline archives optionally include all necessary redistributable artifacts and image layers; report missing/licensed artifacts and do not promise fully offline execution without them. Default exclusions: credentials, tokens, keys, personal files, database contents, private project data. Validate archive path traversal, symlinks, size limits, schema, checksums, signatures/trust and compatibility before planning. No executable autorun scripts from profile bundles. Import does not silently overwrite configuration or enable services. Community profiles can be shared via registry, Git or local files. Exact ZIP schema and CLI flags remain proposed.

## 19. CLI and user experience

### Command groups

| Command | Purpose |
|---|---|
| `scud search --all <query>` | Cross-source search |
| `scud info <source:package>` | Candidate metadata and trust/compatibility |
| `scud install <package>` | Native-first installation |
| `scud install <source:package>` | Explicit source selection |
| `scud install <package> --env <id>` | Explicit environment target |
| `scud list --installed` | Installed native and foreign package instances |
| `scud why <package> --env <id>` | Owners, dependency reason and source |
| `scud remove <package>` | Solver-checked removal preview |
| `scud update --all` | Coordinated per-root upgrades |
| `scud update --env <id>` | Upgrade one environment |
| `scud history` / `scud inspect <transaction-id>` | Durable transaction receipts, and one of them without private data |
| `scud rollback <transaction-id>` | Supported recovery plan; an environment goes back to [its checkpoint](../decisions/scud-txn-003.md) |
| `scud sources list` / `scud sources refresh` | Repository administration |
| `scud env create` / `scud env list` / `scud env enter` | Environment lifecycle |
| `scud exec <env> -- <command>` | Explicit execution in target root |
| `scud export bin` / `scud export app` | Managed host launcher |
| `scud doctor` / `scud repair` | Diagnostics and recovery |
| `scud clean --dry-run` | Preview safe cache/orphan cleanup |

Common options: `--dry-run`, `--json`, `--scope user|system`, `--env`, `--source`, explicit version and `--offline` where meaningful. `--yes` may accept a known plan in automation but must not bypass trust/signature checks or grant new privileges. For sensitive changes, require specific opt-in policy. Stable exit codes distinguish success, no changes, invalid request, conflict, unauthorized, verification failure, backend failure and partial/needs repair. Machine-readable progress/events must avoid terminal-only prompts in automation; document schema versions.

### Illustrative install preview

```text
$ scud install fedora:jq --dry-run

Source:       Fedora (configured supported release)
Target:       fedora-default (new user-scope environment)
Backend:      DNF/RPM inside target root
Host files:   No native system package changes
Dependencies: Calculated by DNF (actual package plan shown here)
Trust:        Approved official repository; verify metadata/artifacts
Export:       fedora-jq (native jq retained if present)
Permissions:  Basic process execution, no additional devices
Recovery:     Environment staging; persistent data excluded
Result:       Preview only, no mutation
```

A real preview must report concrete versions, dependencies, byte estimates and decisions from backend output. A package install is not equivalent to enabling a service. GUI software center should render source badges, environment placement and trust distinctions, provide search/updates/diagnostics, use native IPC authorization and launch the exact same backend plan. Glint can display exported app metadata but should not be a dependency of the package engine.

## 20. Rust implementation and project structure

Use Rust for the orchestration, data models, CLI, environment and transaction logic. Do not rewrite C libraries, OCI runtimes or native package managers simply to make the repository all Rust. AUR/source builds use upstream build tools. Bash may handle limited build/test fixtures; avoid placing critical privilege/security logic in loosely checked shell scripts.

```text
scud/
├── crates/
│   ├── scud-cli/
│   ├── scud-core/
│   ├── scud-api/
│   ├── scud-daemon/
│   ├── scud-resolver/
│   ├── scud-index/
│   ├── scud-transaction/
│   ├── scud-runtime/
│   ├── scud-exec/
│   ├── scud-store/
│   ├── scud-security/
│   ├── scud-cache/
│   └── scud-export/
├── adapters/
│   ├── pacman/
│   ├── aur/
│   ├── apt/
│   ├── dnf/
│   ├── zypper/
│   ├── apk/
│   ├── portage/
│   ├── xbps/
│   ├── nix/
│   ├── flatpak/
│   ├── appimage/
│   └── source/
├── runtimes/
│   ├── native/
│   ├── oci-podman/
│   ├── portable/
│   └── vm-integration/
├── integrations/
│   ├── ferox/
│   ├── xdg-desktop/
│   └── systemd/
├── schemas/
├── fixtures/
├── tests/
├── benchmarks/
├── docs/
│   ├── environment.md
│   └── package.md
├── Cargo.toml
└── README.md
```

These are proposed logical boundaries, not mandatory separate processes or immediate crates. Start with a small Cargo workspace and split crates only when useful for API stability, testing, privilege separation or build independence. The [crate layout decision](../decisions/scud-core-001.md) records which crates exist.

| Library candidate | Purpose |
|---|---|
| `clap` | CLI parsing |
| `serde`, `toml`, `serde_json` | Versioned manifest and IPC schemas |
| `tokio` | Bounded async orchestration and subprocess handling |
| `rusqlite` | Catalog, ownership and transaction metadata |
| `reqwest` | HTTP metadata/artifact operations where native verification is preserved |
| `alpm` | Evaluate Rust libalpm bindings and supported versions |
| `rustix` / `nix` | Linux filesystem/process APIs |
| `zbus` | Versioned local D-Bus API if daemon is necessary |
| `tracing` | Structured diagnostics with redaction |
| `thiserror` | Typed error taxonomy |
| `ratatui` | Optional terminal UI |
| `zip` | Safe archive processing with explicit validation |
| `proptest` | Resolver and manifest invariant tests |

Review upstream maintenance, platform support, licenses and dependency security before locking libraries. Prefer local CLI/IPC over introducing unnecessary HTTP servers. A user-scope CLI should work without an always-running daemon where possible; system operations may use an on-demand privileged broker. Ferox coordinates host updates and its own daemon. Never expose arbitrary root package commands to the GUI or untrusted profile plugins.

### Public API contracts

Model `PackageRequest`, `PackageCandidate`, `PackageIdentity`, `Target`, `NativePlan`, `TransactionPlan`, `TransactionReceipt`, `Inventory`, `OwnershipIntent`, `ExportSpec`, `VerificationResult`, `ErrorCode` and progress events as versioned types. API clients receive an immutable plan fingerprint, explicit capability/authorization requirements and a receipt. Validate stale plans before applying. Expose dry-run and inspection independently of mutation. Avoid exposing raw adapter internals as a stable public API until contracts mature.

## 21. Ferox, Glint and enterprise integration

| Integration | Contract |
|---|---|
| Ferox installer | Request baseline packages and optional profile package plans; headless mode supported |
| Ferox profiles | Submit merged intents, receive conflict explanations, ownership and transaction receipts |
| Ferox recovery | Coordinate host checkpoint, native package DB and selected environment generations |
| Ferox services | Explicit service enablement, approved ports/volumes and restart policies |
| Glint | Consume app catalog, source labels and launch actions; standard desktop exports also work without Glint |
| Other Linux hosts | Discover supported native backend and avoid taking over host policy; proposed future scope |
| Fleet management | Signed policy, source allowlists, staged updates, receipts and repair states via Ferox |

Enterprise/server use requires headless and offline workflows, noninteractive authorization policies, private mirrors, secure credentials, immutable repository snapshots, reproducibility, audit logs, update windows, version/support guarantees and tested recovery. Keep desktop dependencies optional. Distinguish support for hosting server workloads from claims of enterprise-grade reliability. An enterprise LTS channel requires maintained packages, backports, compatibility contracts and security response. Ferox owns those commitments; Scud must be capable of consuming them.

## 22. Testing, observability and performance

### Testing pyramid

| Layer | Coverage |
|---|---|
| Unit | Package identity, source selectors, version adapter calls, manifest parsing, policy and ownership |
| Property-based | No cross-root dependency satisfaction, no removal of protected/owned package, deterministic plan fingerprints |
| Contract | Each adapter implements declared capabilities; errors and inventory match native behavior |
| Integration | Actual isolated Arch, Ubuntu, Debian, Fedora and Kali package transactions |
| VM host tests | Privileged native install/remove/full update, interruption, recovery and boot consistency |
| GUI/hardware | Exports, path mapping, collisions, compositor/audio/GPU support on actual hardware |
| Security | Archive traversal, invalid signatures, malformed repo metadata, unsafe mount/export, untrusted builds, privilege denial |
| Resilience | Disk full, network outage, stale plans, native lock held, process kill, corrupted cache, partial failure |

Test examples: install the same package name in host and Ubuntu; ensure both native package DBs remain correct; remove one without affecting the other; install Fedora package and compare explicit export alias; change a package directly via native manager then reconcile; reject a foreign kernel package; refuse untrusted source without approval; keep a manually owned shared dependency after profile removal; restore a foreign root snapshot and reconcile exports; reject unsafe ZIP extraction; complete a locked offline install only when every artifact is present.

Observability includes structured transaction IDs, phase durations, backend errors, download bytes, source freshness, environment generations, dependency changes, authorization decisions and recovery outcomes. Keep logs local by default, redact secrets and avoid mandatory telemetry. A support bundle is opt-in with a preview of contents. Trace failures to the relevant backend and root rather than presenting generic errors.

### Performance metrics

| Metric | Measure |
|---|---|
| Search latency | Cold index and warm cache, per-source timings |
| Plan latency | Native solver time vs orchestration overhead |
| Install time | Download, verify, native apply, export phases separately |
| Storage | Unique bytes vs logical bytes, cache and environment growth |
| Background cost | Idle process count and RSS/PSS, wakeups |
| Startup | Native vs foreign launch cold/warm, actual workload |
| Reliability | Interrupted transactions recovered, false-success count, test pass matrix |

Benchmark against direct native package operations and comparable Distrobox/Podman workflows. Avoid claiming speedup or negligible overhead until measured on representative systems. Use lazy environment creation, shared immutable layers and verified artifact caches, bounded asynchronous queries and on-demand services. Do not sacrifice correct dependency resolution or signature checks for speed.

## 23. Development roadmap and acceptance criteria

| Phase | Deliverable | Definition of done |
|---|---|---|
| 0 | Existing-tool proof | Demonstrate foreign CLI/GUI app launch and independent package DBs with Distrobox/Podman |
| 1 | Native Scud CLI and metadata | Search/info/install/remove through native Arch-compatible adapter; safe upgrade policy; journal and inventory reconciliation |
| 2 | Foreign environments | Rootless OCI manager plus Ubuntu/Debian/Fedora/Kali adapters, distinct repository trust and native solve |
| 3 | Unified catalog and routing | Explicit and native-first requests; source ranking; dry-run; compatible environment reuse and conflict explanations |
| 4 | Exports and dependency ownership | Correct binary/desktop launchers, collisions, manual/profile owner tracking, safe removals |
| 5 | Transaction/recovery | Durable receipts, failure injection, supported checkpoints, repair and per-root update outcomes |
| 6 | Profiles and ZIP | Ferox API integration, profile package plans, locks, safe portable/offline bundle handling |
| 7 | Extended ecosystems | AUR clean builds, Flatpak, Nix, AppImage and additional distro adapters with independent support gates |
| 8 | Daily-driver and server | GPU/desktop/service integration, headless support, measured reliability/performance |
| 9 | Enterprise | Signed policies, curated repository snapshots, private mirrors, fleet integration and operational support |

### First useful vertical slice

A practical milestone is not implementing fifteen backends. Build one native and one foreign end-to-end path first:

```text
scud search jq --all
  -> resolve native and Ubuntu candidates
scud install ubuntu:jq
  -> create trusted Ubuntu root lazily
  -> apt resolves and installs jq inside that root
  -> reconcile Ubuntu inventory
  -> export a qualified launcher
ubuntu-jq --version
  -> launches successfully without entering a container manually
scud remove ubuntu:jq
  -> removes only Ubuntu instance and Scud-owned export
  -> native host package inventory remains intact
```

Then implement Fedora DNF and Kali/Debian APT roots using the same runtime contract. Validate explicit source choices, different release roots, safe host updates, stale plans and error reporting. Only after that expand source ecosystems and advanced orchestration. Ferox alpha and Glint can progress independently against versioned interfaces. Avoid designing a huge custom solver/runtime before the basic vertical slice proves value.

## 24. Open decisions and technical references

### Decisions still to finalize

- Final Ferox base/repository and release strategy; Arch-derived is currently recommended.
- Exact CLI naming/grammar, default source ranking and environment alias policy.
- Supported native backend versions, Rust FFI vs native CLI tradeoffs.
- OCI runtime, rootless prerequisites, default mount/permission grants, system-scope needs.
- Recovery provider and ability to coordinate Btrfs, boot artifacts and container storage.
- Source trust registry, key management, security update responsibility, offline redistribution and licensing.
- Exact package lock, profile ZIP and public API schemas.
- Scud standalone Linux support scope, distribution matrix and eventual architecture expansion.
- Project naming/trademark availability, licenses and upstream redistribution agreements.

### References and precedents

These are technical references, not claims that the upstream tools already implement Scud's complete design.

- [Arch system maintenance](https://wiki.archlinux.org/title/System_maintenance) — coherent full upgrades and package compatibility.
- [libalpm transaction documentation](https://man.archlinux.org/man/core/pacman/libalpm_trans.3.en) — native package prepare/commit interfaces.
- [Arch User Repository](https://wiki.archlinux.org/title/Arch_User_Repository) and [clean chroot builds](https://wiki.archlinux.org/title/DeveloperWiki:Building_in_a_clean_chroot) — source recipes and compatible build environments.
- [Debian APT authentication (apt-secure)](https://manpages.debian.org/trixie/apt/apt-secure.8.en.html) — repository trust chain.
- [DNF5 documentation](https://dnf5.readthedocs.io/) — RPM ecosystem tooling; consult target-version docs.
- [Fedora documentation](https://docs.fedoraproject.org/) and [Kali documentation](https://www.kali.org/docs/) — distro-specific sources and release guidance.
- [OCI specifications](https://specs.opencontainers.org/) and [Podman documentation](https://docs.podman.io/en/latest/markdown/podman.1.html) — foreign execution foundations.
- [Distrobox](https://distrobox.it/) — existing integrated foreign userland and export workflow.
- [Bedrock Linux](https://bedrocklinux.org/introduction.html) and [FAQ](https://bedrocklinux.org/faq.html) — alternative deeper filesystem integration and tradeoffs.
- [Flatpak documentation](https://docs.flatpak.org/) and [sandbox permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html) — portable applications and scoped integration.
- [Nix reference manual](https://nix.dev/manual/nix/) — store, profile and generation semantics.
- [AppImage documentation](https://docs.appimage.org/) — portable executable application format.
- [XDG Desktop Entry specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/) — standard launchers.

**The central idea:** Scud combines package ecosystems at the orchestration and user-experience layer, not by merging every distribution's files into one root. Native software remains native. Foreign software retains its own compatible userland. Ferox remains a normal, fully controllable Linux system.
