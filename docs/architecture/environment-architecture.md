# Scud — Environment and Execution Architecture

> Planning baseline. Proposed components, workflows, and command examples are not statements of delivered functionality.

> **Project:** Scud | **Product integration:** Ferox | **Status:** Proposed engineering specification | **Revision:** 0.1 · 2026-12-07
>
> One Linux kernel. Independent distribution userlands. One coherent user experience.

This document specifies how Ferox can run software packaged for Ubuntu, Debian, Kali, Fedora, Arch and other Linux distributions without making their package managers compete over the same root filesystem. It records the architecture discussed in the Codz project, plus recommended implementation details that require validation. No Scud commands or performance claims in this document represent an already implemented product.

**Companion:** [Package management architecture](package-management-architecture.md) · [Scud project](https://github.com/Astraive/Scud) · [Ferox project and vision](https://github.com/Astraive/Ferox) · [Glint project](https://github.com/Astraive/Glint)

## Contents

1. [Purpose and design commitments](#1-purpose-and-design-commitments)
2. [Why cross-distribution execution works](#2-why-cross-distribution-execution-works)
3. [Execution strategies and architecture](#3-execution-strategies-and-architecture)
4. [Environment identity and lifecycle](#4-environment-identity-and-lifecycle)
5. [Bootstrapping distribution userlands](#5-bootstrapping-distribution-userlands)
6. [Filesystem and storage](#6-filesystem-and-storage)
7. [Application launch and desktop integration](#7-application-launch-and-desktop-integration)
8. [Project development environments](#8-project-development-environments)
9. [Services and networking](#9-services-and-networking)
10. [Graphics, GPU and hardware](#10-graphics-gpu-and-hardware)
11. [Security and trust boundaries](#11-security-and-trust-boundaries)
12. [Updates, recovery and persistent data](#12-updates-recovery-and-persistent-data)
13. [Portability and profile integration](#13-portability-and-profile-integration)
14. [CLI and API contract](#14-cli-and-api-contract)
15. [Implementation structure](#15-implementation-structure)
16. [Proof of concept](#16-proof-of-concept)
17. [Compatibility limits](#17-compatibility-limits)
18. [Performance and testing](#18-performance-and-testing)
19. [Roadmap and open decisions](#19-roadmap-and-open-decisions)
20. [Technical references](#20-technical-references)

## 1. Purpose and design commitments

Ferox is a universal power-user Linux distribution with 67 optional composable profiles. Scud is its default package engine; Glint is its default desktop customization integration, not a required compositor. The main differentiator is package freedom and host control, not forcing users to adopt profiles or containers for every task. Scud should remain independently usable on other Linux hosts, although standalone support is still a proposed product direction.

| Commitment | Consequence |
|---|---|
| Native first | Compatible host packages install through the host's native package manager. |
| Separate ownership | APT, DNF and other foreign managers do not write into host `/usr`, `/etc`, package databases or boot files. |
| One kernel by default | Foreign userlands are processes sharing the host kernel, not virtual machines. |
| Lazy provisioning | A Fedora environment does not exist until needed or requested. |
| Reuse environments | Compatible applications share an appropriate environment; no container per application by default. |
| User control | Explicit sources and environments override automatic placement within safety/compatibility limits. |
| Optional isolation | Normal trusted applications can receive deliberate integration; risky workloads use restricted environments or dedicated VMs. |
| Transparent UX | Applications can be launched from normal shells or desktop launchers without entering a container manually. |
| Honest compatibility | Unsupported host-level packages and unresolved requirements are explained rather than silently forced. |
| Headless support | The runtime must work without a desktop, Glint or a GUI. |

## 2. Why cross-distribution execution works

A distribution comprises a kernel, libraries, executable programs, package metadata, configuration and policy. Linux exposes a userspace ABI (system calls, executable loading, file descriptors, networking, etc.). An application built for a different distribution can often execute on the host kernel if the CPU architecture, kernel capabilities, executable loader, userspace ABI and dependencies match. The main incompatibilities are userspace and configuration assumptions, not a requirement for a second Linux kernel.

For example, an Ubuntu ELF binary might declare an interpreter such as `/lib64/ld-linux-x86-64.so.2` in its ELF program header. It may need specific versions of glibc, OpenSSL and other libraries. Simply copying the executable into Arch can cause missing library or symbol-version errors. Providing its expected Ubuntu root lets the loader find the matching interpreter and libraries. Kernel-version assumptions, devices and services still matter.

```mermaid
flowchart TB
    subgraph H[Native Ferox / Arch root]
      P[pacman] --> HA[Native applications and libraries]
    end
    subgraph U[Ubuntu root]
      A[apt + dpkg] --> UA[Ubuntu binaries and libraries]
    end
    subgraph K[Kali root]
      KA[apt + dpkg] --> KB[Kali binaries and libraries]
    end
    subgraph F[Fedora root]
      D[dnf + rpm] --> FA[Fedora binaries and libraries]
    end
    HA --> L[Shared Linux kernel ABI]
    UA --> L
    KB --> L
    FA --> L
    L --> HW[CPU / RAM / GPU / disk / devices]
```

### The failure case we must avoid

If `pacman`, `apt` and `dnf` all manage `/usr/lib` in the same root, each has only a partial record of ownership and dependency requirements. A library replacement can break native binaries or leave another manager believing an incompatible file is valid. Even a unified package database cannot solve conflicting ABI requirements by itself. Ubuntu, Debian and Kali use APT, but they must not share repositories or a single package database by default. Similarly Fedora and openSUSE both use RPM without being interchangeable distributions.

### What is an environment?

An environment is a named execution context with an independently managed root, repositories, architecture, package database, storage, network policy, identities and integration permissions. It can be native (host), a persistent foreign root, a temporary build environment, a restricted workload or a VM-backed guest. Profiles request capabilities; they do not inherently create separate environments.

## 3. Execution strategies and architecture

| Strategy | Use | Boundary | Default |
|---|---|---|---|
| Native host | Core utilities, compilers, drivers, compositor, kernel | Host trust | Yes for compatible packages |
| OCI foreign userland | Distro-specific CLI/GUI apps and toolchains | Namespaces, user mapping, cgroups, permissions; shared kernel | Primary foreign strategy |
| Restricted OCI environment | Trusted-but-less-integrated tasks; isolated builds | Separate home, network, IPC, mounts, reduced capabilities | When policy demands |
| Portable backend | Flatpak, AppImage, Nix | Respective backend's semantics; not one shared sandbox model | Source-specific |
| VM-backed environment | Untrusted code, malware analysis labs, custom kernels | Separate guest kernel plus hypervisor controls | Explicit high-risk use |
| Deep strata integration | Cross-distro filesystem composition (research) | Complex custom glue | Not initial scope |
| Repackaging | Carefully maintained native port of a foreign application | Host package ownership | Explicit exception only |

Do not build a custom kernel, container engine or hypervisor to prove the concept. Start with rootless Podman and OCI images; prefer its supported APIs/commands over managing raw namespaces ourselves. A runtime adapter interface keeps future systemd-nspawn, alternative OCI backends, or a research-level strata backend possible. Plain chroot is not a security boundary.

```mermaid
flowchart TD
  CLI[Scud CLI / API / Ferox profiles] --> PLAN[Placement and capability policy]
  PLAN --> HOST[Native adapter]
  PLAN --> E[Environment manager]
  PLAN --> PORT[Portable backend adapters]
  E --> OCI[OCI runtime adapter / Podman]
  E --> VIRT[Ferox VM integration]
  OCI --> STORE[Images, roots, volumes and state]
  OCI --> BRIDGE[Launch / filesystem / desktop / network bridges]
  HOST --> K[Linux host kernel]
  BRIDGE --> K
  VIRT --> GK[Guest kernel]
  PORT --> K
```

### Native-first placement policy

1. Resolve explicit source, release and environment selectors. Do not silently substitute an Arch package for an explicit Fedora request.
2. Detect host-only capability requirements (bootloader, kernel module, firmware, host display manager, host init configuration). Reject foreign placement and propose a compatible host alternative.
3. If no source is specified, prefer a trusted compatible installed/native candidate, then configured alternative sources. Present ambiguity rather than selecting an untrusted candidate silently.
4. If a foreign source is selected, search existing environments for compatible release, architecture, repository set, policy and satisfiable dependencies.
5. Reuse a suitable environment or propose a new one; a package version conflict, a distinct trust domain or a project's reproducibility constraint can require a different instance.
6. Choose stricter isolation for untrusted build inputs and VM isolation for high-risk execution. Never automatically escalate host privileges to satisfy a package.
7. Present a plan including disk/network use, permissions, service changes, environment creation and any exports. Commit after authorization.

## 4. Environment identity and lifecycle

An environment ID is immutable and distinct from a display name or image tag. Two environments named `ubuntu` and `ubuntu-ml` may use the same release but have different package sets or sharing policies. A distro name alone is insufficient to identify a usable environment.

| Field | Meaning |
|---|---|
| `id` | Stable UUID or opaque ID |
| `name` | Unique user-visible alias within a scope |
| `distribution` | Canonical userland family, e.g. ubuntu |
| `release` | Release identifier or rolling snapshot policy |
| `arch` | Target CPU architecture |
| `image_ref`, `image_digest` | Requested base and resolved immutable image identity |
| `repositories` | Ordered, trusted source set plus keys/pinning policy |
| `backend` | Native, Podman OCI, portable or VM |
| `scope` | User, system or project; explicit owner UID |
| `policy` | Integration and trust class |
| `generation` | Current committed runtime/root generation |
| `native_inventory` | Backend-observed package state fingerprint |
| `exports` | Command/application aliases with ownership and generation |
| `volumes` | Data mounts and backup policies, separate from package state |

```toml
# Illustrative environment manifest; schema and CLI subject to review
schema = 1
name = "ubuntu-dev"
distribution = "ubuntu"
release = "24.04"
arch = "x86_64"
backend = "oci"
scope = "user"

[image]
reference = "docker.io/library/ubuntu:24.04"
# The lock records an actual resolved digest; a mutable tag is not a lock.

[integration]
home = "project-only"
wayland = false
audio = false
network = "private"
ssh_agent = false

[resources]
# Example policy; unset limits allow normal host scheduler behavior.
cpus = 4
memory_mib = 8192
```

```mermaid
stateDiagram-v2
    [*] --> Absent
    Absent --> Provisioning: create
    Provisioning --> Ready: verify and register
    Provisioning --> Failed: error
    Ready --> Running: launch or service start
    Running --> Ready: last job exits
    Ready --> Updating: plan and lock
    Updating --> Ready: commit and validate
    Updating --> NeedsRepair: interrupted or failed mutation
    NeedsRepair --> Ready: reconcile / restore
    Ready --> Archived: export / archive
    Ready --> Removing: approved delete
    Removing --> Absent: remove root and exports
    Failed --> Absent: clean staging resources
```

State transitions are durable. The runtime detects running processes and active services; no destructive mutation while an environment is in use without an explicit stop or side-by-side generation switch. Creation is idempotent by request ID; concurrent install operations targeting the same environment are serialized. Distinct roots may be processed concurrently under bounded resource limits. A failed provision cleans only its staging artifacts, never another environment's volumes.

## 5. Bootstrapping distribution userlands

### Supported image/bootstrap model

| Distribution | Initial root source | Package manager inside | Notes |
|---|---|---|---|
| Ferox / Arch | Native host; separately provisioned Arch root when needed | pacman | No partial upgrades; use coherent snapshots. |
| Ubuntu | Official OCI image or validated bootstrap | apt + dpkg | Named release, Ubuntu keys and repos. |
| Debian | Official OCI image or debootstrap-based root | apt + dpkg | Separate stable/testing/unstable policies. |
| Kali | Official Kali container image | apt + dpkg | Separate rolling repositories; explicit security tools. |
| Fedora | Official Fedora OCI base | dnf / rpm | Release-specific; DNF version varies by image. |
| Alpine | Official Alpine base | apk | musl ABI; not interchangeable with glibc. |
| openSUSE | Official compatible base image | zypper / rpm | Distinguish Leap/Tumbleweed. |
| Gentoo | Verified stage or supported image | Portage | Source build cost and profile constraints. |
| Void | Verified compatible root/image | xbps | Distinguish musl/glibc variants. |

Initial priority is Arch host plus Ubuntu, Debian, Fedora and Kali. Other backends must pass compatibility tests before advertised as supported. Images can be minimal but must contain a functioning package manager, release identity, trusted key material, basic runtime and user setup. Scud should not install an entire graphical desktop in each environment.

### Bootstrap sequence

```mermaid
sequenceDiagram
    participant C as scud
    participant R as Registry / bootstrap source
    participant O as OCI runtime
    participant D as Distro adapter
    participant S as Scud state
    C->>R: Resolve tag and target architecture
    R-->>C: Image manifest and digest
    C->>C: Verify trust and policy
    C->>O: Pull verified digest; create staging root
    C->>D: Initialize distro repositories and keyrings
    D->>O: Validate package database and users
    C->>O: Run smoke tests
    C->>S: Commit environment ID and generation
    S-->>C: Ready receipt
```

Use fully qualified image references, record digests, check registry trust separately from distro package trust and verify architecture. Image digest pins bytes but does not authenticate the publisher by itself. Avoid accidentally running an image entrypoint during bootstrap. Minimal images may lack `sudo`, interactive shells or systemd; install only approved essentials, create users/mappings deliberately and use runtime exec for package administration inside the root. Do not forward host secrets into the bootstrap process. Keep package keyrings within the root or adapter-specific trust store; never import unrelated keys into host trust.

### Environment reuse decision

A candidate environment is reusable only if release/architecture, repositories, trust class, required devices, project constraints and native solver result are compatible. Package names are insufficient. For example, an Ubuntu ML workspace requiring older Python should not force changes to another Ubuntu development environment. A side-by-side language venv might suffice; if core distro libraries conflict, use a distinct root. An app-specific root is an option, not the default.

## 6. Filesystem and storage

### Logical layout (not a promise of Podman's physical paths)

```text
/
├── usr/                         # native host-owned binaries/libraries
├── etc/
│   ├── ferox/
│   └── scud/                     # administrator policy
├── var/lib/ferox/                # system profile and recovery metadata
├── var/lib/scud/                 # optional system scope state
│   ├── state.db
│   ├── environments/<id>/manifest.toml
│   ├── transactions/<id>/receipt.json
│   └── exports/
├── var/cache/scud/               # system-scope verified artifacts
├── home/<user>/
│   ├── .config/scud/             # XDG_CONFIG_HOME equivalent
│   ├── .local/share/scud/        # XDG_DATA_HOME equivalent
│   │   ├── state.db
│   │   ├── environments/<id>/
│   │   └── exports/
│   ├── .local/state/scud/        # journal / local state
│   ├── .cache/scud/              # XDG_CACHE_HOME equivalent
│   └── .local/bin/               # optional managed executable aliases
└── boot/                         # host-only boot artifacts
```

Use backend-managed storage for OCI image layers and writable container roots; avoid editing Podman's private storage metadata. In rootless mode, Podman normally maintains storage under the user's data directory. Paths above describe Scud metadata and conceptual roots, not a second unmanaged copy of every layer. For a non-OCI backend, `/var/lib/scud/environments/<id>/rootfs` can be a real root. Keep user/system scopes distinct. Protect local state using ownership and permissions; SQLite is coordination state, not a replacement for native package databases.

| Storage class | Lifetime | Policy |
|---|---|---|
| Image/base layers | Shared by compatible environments | Content-addressed, verified; garbage collected when unreferenced |
| Writable root | Per environment/generation | Package changes; include native DB in rollback |
| Package cache | Scoped by source/trust/architecture | Deduplicate exact verified blobs; quota and eviction |
| Project mounts | User-managed | Explicit read/write rights; not automatically backed up |
| Persistent service volumes | Independent of root | Backup and migration separately |
| Build scratch | Disposable | No implicit access to host secrets |
| Export metadata | Per environment | Reconcile after mutation or deletion |

Do not deduplicate incompatible libraries merely because their filenames match. Share immutable identical layers/artifacts by digest; use copy-on-write where supported, avoid cross-root hardlinks that permit mutations. Detect insufficient space, unsupported backing filesystems, inode exhaustion and rootless subuid/subgid configuration. Offer supported storage relocation and quota management. Network filesystem support is backend-dependent; do not assume rootless OverlayFS works on arbitrary NFS home directories.

### Shared files and configuration

Use a curated per-environment mount table. Recommended default for project environments is a private home plus explicitly shared project directories. A trusted desktop environment can opt into broader home access for convenience. Never mount host `/usr`, `/etc`, `/var/lib/pacman`, `/boot`, credential directories, Docker socket or all devices as an automatic fallback. Same UID mapping helps file access, but does not guarantee compatible ACLs, SELinux labels or permissions.

Keep application configuration segregated when same-named apps have conflicting versions. Map desktop file-open paths explicitly; reject unmapped paths instead of granting broad host access. Carefully handle symlinks and paths in project mounts. Environment-specific dotfiles and config migrations should never overwrite a user's host configuration without consent.

## 7. Application launch and desktop integration

### CLI application export

A successful foreign package install is not enough. Scud discovers valid executable entrypoints from package metadata and explicit user selections, generates managed aliases, records ownership, and starts the appropriate environment on demand. It must not blindly export every executable or library tool into PATH.

```bash
# Proposed Scud commands, not an existing implementation.
scud install ubuntu:jq
scud exec ubuntu -- jq --version
scud export bin --env ubuntu /usr/bin/jq --as ubuntu-jq
ubuntu-jq --version
```

A generated wrapper is conceptually equivalent to:

```sh
#!/bin/sh
exec scud exec ubuntu -- /usr/bin/jq "$@"
```

Production wrappers should bind an immutable environment ID and validated executable, preserve argument boundaries, forward signals and exit status, avoid shell interpolation, and resolve the current committed generation. `scud exec` handles startup, UID mapping, environment allowlist, working-directory translation, and terminal IO. No `eval` or untrusted string concatenation. Support stdin/stdout/stderr, pipelines, exit codes, interactive TTY allocation only when requested/detected, Ctrl-C and child-process cleanup. Exported package binaries are not host-native libraries or a general host `PATH` overlay.

### Name collisions

If native `jq`, Ubuntu `jq`, and Fedora `jq` coexist, native `jq` retains its normal name. Foreign exports use qualified aliases (`ubuntu-jq`, `fedora-jq`) unless a user explicitly selects a different default. Never overwrite unmanaged files or aliases. A consistent dispatcher can offer `scud run ubuntu:jq -- ...`; `scud exec` disambiguates named environments. Track aliases in state and remove only Scud-owned entries when their provider disappears.

### Graphical apps

```mermaid
sequenceDiagram
    participant U as User / desktop launcher
    participant S as Scud launcher
    participant E as Environment runtime
    participant W as Host Wayland / portal
    participant A as Host audio / GPU
    U->>S: Open Ubuntu-installed VLC
    S->>S: Resolve export, permissions and generation
    S->>E: Start root if needed and exec VLC
    E->>W: Connect approved display / portal endpoints
    E->>A: Use approved audio and render device access
    E-->>U: Application window and exit status
```

| Integration | Implementation direction | Caution |
|---|---|---|
| Desktop entry | Generate host `.desktop` file with validated `Exec` launcher | Parse desktop-entry field codes correctly; never trust arbitrary Exec scripts |
| Icons | Export allowed icon assets to XDG icon locations or managed paths | Validate paths and asset types |
| Wayland | Share appropriate compositor socket only for approved apps | Permissions vary; compositor protocol features are not uniform |
| X11 / Xwayland | Explicit opt-in with scoped authentication where possible | X11 access can expose other clients; not a strong security boundary |
| Audio | Approved PipeWire/PulseAudio socket integration | Microphone access separate from playback where feasible |
| File picker | Portals/explicit path grants where feasible | File descriptor/path handling and permission broker compatibility |
| Clipboard | Via supported display/portal mechanism | Sensitive content exposure; policy-dependent |
| Notifications | Narrowly scoped D-Bus/portal integration | Avoid unrestricted host session bus |
| MIME associations | Register optional, user-approved default handlers | Do not hijack existing defaults |
| GPU | Render nodes and compatible userspace stack | Host kernel driver remains authoritative |

Glint does not need to know package manager internals. Scud exports standard XDG application metadata; Glint may read a versioned app catalog API for source labels, environment status, launch actions and widgets. KDE, GNOME, Hyprland and other supported desktops can launch the same exported entries independently. No mandatory Glint dependency on headless systems.

## 8. Project development environments

Foreign shared libraries do not become native host libraries automatically. If a project needs Ubuntu's `libssl-dev`, compile with the compiler, headers, linker and runtime from that Ubuntu environment. Native code that links incompatible foreign libc or OpenSSL is not made safe by setting `LD_LIBRARY_PATH` globally. Build targets and deployment userspace should match.

```bash
# Proposed
scud env create ubuntu-dev --distro ubuntu --release 24.04
scud env install ubuntu-dev -- build-essential libssl-dev pkg-config
scud exec ubuntu-dev -- cc --version
scud exec ubuntu-dev -- make
```

Development tooling integration must support editable source mounts, working-directory mapping, Git configuration opt-in, language-specific version managers and per-project environment locks. IDE backends/debuggers can execute inside the environment while the UI is native; inspect ptrace requirements explicitly. SSH-agent forwarding and credential helper access must be opt-in and scoped. Separate project dependencies from host-wide installs. Avoid imposing a specific IDE.

## 9. Services and networking

A GUI application and a long-running database have different lifecycle requirements. Package installation must not automatically enable all services. Distro maintainer scripts may assume an init system or try starting daemons; adapters must control these effects inside the environment, record attempts, and report packages that need a real service manager. APT's service policy hooks can help, but are not a general script sandbox.

| Network policy | Behavior |
|---|---|
| Private | Independent network namespace, outbound connectivity subject to policy; no implicit host ingress |
| Offline | No network access; useful for reproducible execution/build steps |
| Host-integrated | Explicit permission to share host network; avoid for untrusted code |
| Lab | Isolated virtual network for authorized test environments, no uncontrolled bridge to production |

For a foreign database, create an explicit service descriptor, mount a persistent data volume, publish a user-approved host port, configure health checks and use systemd integration (e.g., appropriate Podman/Quadlet support) instead of ad-hoc permanent background scripts. Reserve ports centrally, default to loopback where suitable, and show port conflicts before enabling. Scope system services to authorized administrators; user services must work without root. Running a full systemd inside every application container is unnecessary; support a separate system-container mode if required and tested.

```mermaid
flowchart LR
  C[Host client] --> P[Approved localhost port]
  P --> DB[Database process in foreign root]
  DB --> V[Persistent data volume]
  M[Host service manager] --> R[Runtime lifecycle]
  R --> DB
```

Logs, health, start/stop/restart and resource usage belong to the service interface. On package upgrades, report when a service must be restarted. Coordinate database schema migrations with its backup/restore procedures; package rollback does not automatically reverse application data migrations. Enterprise deployments require monitoring, audit, access control, staged releases and reproducibility, not merely a service container.

## 10. Graphics, GPU and hardware

GPU acceleration is feasible, but not guaranteed for every driver/environment combination. Kernel drivers, firmware, power controls and display configuration remain native to the host.

| Resource | Integration | Constraint |
|---|---|---|
| Intel/AMD graphics | Appropriate `/dev/dri` render nodes and compatible userspace Mesa/Vulkan components | Match driver interfaces and permissions; test multi-GPU |
| NVIDIA | Supported host driver plus compatible userspace libraries; consider NVIDIA Container Toolkit/CDI where supported | CUDA/NVIDIA library and kernel-driver compatibility |
| CUDA/ROCm | Environment-specific toolkits/frameworks | Actual GPU model, kernel driver, supported runtime versions and device groups |
| USB/serial | Explicit device selection, group and ownership checks | No default all-device mapping |
| Wireless research | Dedicated authorized adapters and explicit privileges or VM passthrough | Driver and regulatory constraints; no promiscuous access by default |
| Audio/camera | Narrow access via supported services/portals/devices | Permission and privacy controls |
| Kernel modules | Host-native only | Module must match running host kernel and signing policy |

Probe capabilities before advertising acceleration. If unavailable, provide a clear CPU fallback if the workload supports it; never silently claim hardware acceleration. For high-risk device use, prefer dedicated VM/lab isolation. GPU passthrough can reduce isolation or require exclusive devices; treat it as a separate design/test track.

## 11. Security and trust boundaries

### Isolation is not the same as integration

Rootless containers share the host kernel and can access any explicitly mounted data with the effective permissions granted to them. A Distrobox-like environment that shares home, agent sockets or host display can be convenient but should be considered trusted-user software. Rootless is not a guarantee against credential theft or kernel vulnerabilities. A rootful privileged container is not an appropriate default solution to compatibility problems.

| Class | Default grants | Suitable workloads |
|---|---|---|
| Trusted integrated | Explicit project/home and chosen desktop resources | Known applications from trusted sources |
| Restricted | Private home, limited mounts, network policy, no host session secrets | Builds or tools needing separation |
| Service | Dedicated identity, volumes, ports and resource limits | Databases/web services |
| Disposable VM | Separate guest kernel, isolated disk/network, controlled sharing | Untrusted binary and malware analysis labs |

Security design: rootless OCI where feasible; user namespaces, mount namespaces, seccomp, dropped capabilities, no-new-privileges and cgroups; use host LSM policy where available. A privileged daemon should expose typed, minimal operations with Polkit or equivalent authorization, not arbitrary root shell execution. Avoid passing caller-supplied environment variables into privileged operations. Validate source and image identities, mount paths, symlinks, export names and archive content. Separate user scopes and system scopes. Log privilege decisions and redact secrets. Revoke capabilities on policy changes via new launches or controlled restarts; do not claim instant revocation for already-running processes.

| Threat | Control |
|---|---|
| Package script writes to host | Execute in intended root with restrictive mounts, not on host as root unless explicitly native and trusted |
| Malicious build recipe | Review changes; isolated build worker without credentials; artifact provenance |
| Host file overwrite via mount | Explicit mount allowlist, path checks, no sensitive defaults |
| Command/desktop entry injection | Typed argument arrays, validated exports, no shell evaluation |
| Image tag changes | Digest pinning plus publisher trust verification |
| Host credential leakage | No default agent, token, keyring or environment-secret forwarding |
| Cross-user interference | UID-separated storage, per-scope permissions, native locking |
| Resource exhaustion | Quotas, bounded concurrency, cgroup limits, archive expansion limits |
| Untrusted malware | Separate VM, controlled network/sharing, snapshots; no claim of perfect containment |

## 12. Updates, recovery and persistent data

The root and its native package database form a consistency unit. Updating is a durable transaction coordinated by Scud, with per-environment locks and a recorded recovery method. Prefer a staged generation when the backend supports cheap cloning, or a tested backup/snapshot mechanism. Do not rely on a universal rollback button when no reversible snapshot exists.

```mermaid
flowchart TD
  P[Prepare update plan] --> L[Lock and check inventory]
  L --> V[Verify artifacts and available space]
  V --> S{Recovery method available?}
  S -->|Yes| C[Create consistent checkpoint]
  S -->|No| A[Disclose limitations and require policy approval]
  C --> U[Apply native manager in target root]
  A --> U
  U --> T[Smoke test and reconcile inventory]
  T -->|Pass| X[Commit generation and exports]
  T -->|Fail| R[Restore or mark needs repair]
```

Separate system root rollback (Ferox ownership) from foreign environment rollback (Scud ownership). Ferox can coordinate a recovery point across host package state and participating Scud generations. Btrfs snapshots are not recursive; boot partitions, separate subvolumes, container storage and persistent volumes need explicit treatment. If Scud is operating independently on a host without snapshots, support backup/recreate where possible and disclose the limitations. A global operation across roots is not a distributed atomic transaction: retain per-root outcomes, repair plans and receipts. Database and external side effects may not be reversible.

Running applications can use old libraries mapped into memory after an upgrade; detect affected processes and recommend restart. Do not forcibly stop workloads without policy or consent. Retain a configurable set of healthy generations, garbage collect only unreferenced layers and artifacts, and protect ongoing jobs. Removal deletes managed roots/exports only after preview; persistent data is retained by default.

## 13. Portability and profile integration

Ferox profiles remain optional. They request packages, compatible runtimes, permissions and services through versioned Scud APIs. One generic profile engine handles the 67 profiles; no environment per profile unless requirements justify one. Profile import/export as `.zip` is a confirmed Ferox feature requirement. Scud supplies environment and package manifests/locks for those archives.

| Export kind | Contents | Limitation |
|---|---|---|
| Environment manifest | Distro/release/architecture/repositories/policy, requested packages | Re-resolves when imported unless locked |
| Reproducible lock | Resolved package versions, artifact digests, base digest and native solver context | Exact restore requires artifacts and compatible host capabilities |
| Offline bundle | Verified redistributable image layers/packages plus manifests/locks | Large; licensing and source availability apply |
| Data backup | Explicit selected persistent volumes | Separate from portable profile, may contain sensitive data |

```bash
# Proposed CLI
scud env export ubuntu-dev -o ubuntu-dev.zip
scud env import ./ubuntu-dev.zip --dry-run
ferox profile export fullstack ai -o workstation.zip
ferox profile import ./workstation.zip
```

Recommended archive: `manifest.toml`, `environments/`, `locks/`, optional `artifacts/`, `checksums.sha256`, optional signature/attestation. Do not export secrets, credentials, private keys, personal files or service data by default. Validate schema version, archive limits, path traversal, symlink/device entries, digest and signature policies before extracting or acting. Checksums verify integrity, not publisher identity. Import previews package/service/mount changes, host capability differences and conflicts; no arbitrary autorun scripts. Do not silently enable services or overwrite personal settings.

## 14. CLI and API contract

All commands below are proposed. Consistent `--dry-run`, `--json`, `--scope`, `--env` and noninteractive mode should be available where applicable. Names are subject to final CLI design.

| Command | Purpose |
|---|---|
| `scud env list` | Show distro, release, state, scope and package counts |
| `scud env create ubuntu-dev --distro ubuntu --release 24.04` | Create named environment |
| `scud env inspect ubuntu-dev` | Show manifest, image digest, permissions, mounts, state |
| `scud env enter ubuntu-dev` | Interactive shell |
| `scud exec ubuntu-dev -- jq --version` | Execute without changing host shell |
| `scud run fedora:jq -- --version` | Launch a resolved exported package entrypoint |
| `scud env update ubuntu-dev` | Plan and update one environment |
| `scud env stop ubuntu-dev` | Stop workloads with confirmation where needed |
| `scud env checkpoint ubuntu-dev` | Keep the root as it is now |
| `scud rollback <operation or checkpoint>` | Build the next generation [from a checkpoint](../decisions/scud-txn-003.md) |
| `scud env export ubuntu-dev -o ubuntu-dev.zip` | Portable manifest/lock archive |
| `scud env import ubuntu-dev.zip --dry-run` | Validate/preview import |
| `scud env remove ubuntu-dev` | Preview root/exports removal; retain data by default |
| `scud env doctor ubuntu-dev` | Diagnose runtime, storage, UID map, network, hardware and inventory |

API objects: `EnvironmentSpec`, `EnvironmentHandle`, `EnvironmentCapabilities`, `ExecutionRequest`, `MountGrant`, `ServiceSpec`, `ExportSpec`, `SnapshotRef`, `EnvironmentReceipt`. Model errors with typed categories (`UnsupportedArchitecture`, `MissingCapability`, `RepositoryConflict`, `PermissionDenied`, `Busy`, `NeedsRepair`, `OfflineArtifactMissing`). Expose stable JSON schemas for CLI and versioned local IPC for Ferox. Use structured command invocations and explicit deadlines. Do not expose raw arbitrary privileged runtime arguments through untrusted manifests.

## 15. Implementation structure

```text
scud/
├── crates/
│   ├── scud-core/             # identities and policy types
│   ├── scud-runtime/          # environment lifecycle and backend traits
│   ├── scud-exec/             # launcher, signals, IO, exports
│   ├── scud-store/            # metadata, generations and inventory
│   ├── scud-security/         # trust, grants, validation
│   ├── scud-transaction/      # locks, durable journal, recovery
│   ├── scud-api/              # versioned external contract
│   └── scud-cli/              # CLI frontend
├── runtimes/
│   ├── native/
│   ├── oci-podman/
│   ├── portable/
│   └── vm-integration/
├── integrations/
│   ├── xdg-desktop/
│   ├── systemd/
│   └── ferox/
├── schemas/
├── fixtures/
├── tests/
└── docs/
```

Rust is recommended for core, CLI and lifecycle coordination; `serde`, `tokio`, `clap`, `rusqlite`, `rustix`, `zbus`, `tracing`, `thiserror` are candidate libraries. Use native Linux facilities and supported Podman interfaces. System-scoped operations may use a narrowly privileged broker; user-scoped operations should not require a daemon or root by default. Logical crates are not mandatory individual services. The [crate layout decision](../decisions/scud-core-001.md) records which crates exist. Start with CLI adapters and tested typed output; replace with stable library/API bindings selectively as needed. Avoid rewriting OCI runtimes or Linux namespaces.

## 16. Proof of concept

This is an existing-tool demonstration, not Scud functionality. It can be tested on a compatible Arch host using Distrobox and Podman. A full `pacman -Syu` upgrades the host; review Arch news and take appropriate recovery precautions first. Use a trusted test machine, adequate storage and configured rootless Podman. The Distrobox environment integrates with the host and is not a security sandbox.

```bash
sudo pacman -Syu podman distrobox

distrobox create --name scud-demo-ubuntu \
  --image docker.io/library/ubuntu:24.04

distrobox enter scud-demo-ubuntu
sudo apt update
sudo apt install jq
jq --version
# Use a separate export path or alias to avoid overwriting a native jq.
distrobox-export --bin /usr/bin/jq --export-path ~/.local/bin
exit
```

If the export is supported by the installed Distrobox version and has no naming conflict, ensure `~/.local/bin` is on PATH and run the exported command. Inspect `command -v jq` to determine which binary/wrapper is selected. If a native command already exists, invoke the exported path explicitly or use Distrobox's documented alias option after checking help. Confirm `/etc/os-release` inside the environment versus host; inspect the environment package database and show the host pacman inventory unchanged by the APT install. Remove the test export and environment using documented Distrobox commands only after confirming no needed data resides there.

**Status on 2026-12-28:** the command-line part was run once on 2026-12-25 with the owner's approval, on a pinned Arch host and Ubuntu 24.04 guest in a disposable virtual machine. The [receipt](../../tests/receipts/scud-proof-001.md) has the result. That run exported a link named `ubuntu-jq` instead of `jq`, so no native name was hidden. The graphical part was run once on 2026-12-27, with an approval of its own: a calculator of the guest opened one window on the virtual machine's screen and closed normally ([receipt](../../tests/receipts/scud-feas-003.md)). No physical screen or graphics card took part. An independent AI agent decided the [M0 gate](../decisions/scud-qa-m0.md) as passed for exactly this scope.

A parallel experiment uses an official Fedora base image, enters the environment, installs a simple utility with DNF, and exports it with a distinct name. The experiment proves independent package ownership and transparent execution, not complete compatibility or performance. Kali can use an official container image with its own APT repositories. Scud must make this workflow automatic, consistent and policy-aware.

## 17. Compatibility limits

| Workload | Expected path | Limitation |
|---|---|---|
| CLI utilities | Native or foreign root | Generally straightforward; verify dependencies and architecture |
| Desktop apps | Exported foreign root or portable app | Display/audio/file integration and GPU compatibility vary |
| Compilers | Toolchain in selected root | Build and link against that root's libraries |
| Language runtimes | Host runtime manager or environment | Different versions may share language-specific isolation |
| Databases | Managed service environment | Port conflicts, persistent data, migrations |
| AI frameworks | Foreign root with GPU capability checks | Driver and hardware compatibility |
| Kernel module / DKMS | Native host package/build | Must match kernel and signing policy |
| Bootloader / initramfs | Ferox host | Not exposed from foreign environment |
| Desktop compositor / login manager | Native host preferred | Deep session integration not generically portable |
| Full OS with distinct kernel | VM | Not a shared-kernel root |
| Foreign CPU architecture | Optional emulation research | Not native-speed or universal support |

Package availability is not package usability. Scud should report `available`, `installable`, `tested`, `limited`, `unsupported` separately. An adapter that can download an RPM does not automatically establish every RPM's runtime compatibility. Cross-distro foreign library imports into host programs, automatic replacement of core host components, and transparent mixing of all package databases are explicitly excluded.

## 18. Performance and testing

CPU execution in a shared-kernel environment can approach native because there is no guest CPU virtualization, but filesystem layering, startup, networking, IPC and GPU integration can impose overhead. Disk cost includes base layers and independent dependency sets; memory includes actual processes, page cache and runtime helpers. Do not promise a fixed percentage without measurements. Lazy bootstrap, shared verified layers, bounded background work, optional prewarming and rootless on-demand runtime startup are proposed optimization approaches.

| Benchmark | Compare | Record |
|---|---|---|
| Cold/warm launch | Native vs foreign same workload | Wall time, p50/p95, runtime already running? |
| CPU compilation | Matched compiler/workload | Time, CPU, peak RSS, cache conditions |
| Filesystem | Matched root/workload | IOPS, throughput, latency, backend filesystem |
| GUI and GPU | Matched app/settings/driver | Startup, frame time, CPU/GPU utilization |
| Disk and memory | Fresh vs populated environment | Unique bytes, shared layers, per-process RSS/PSS |
| Network/service | Native vs private/host network | Latency, throughput, process and port behavior |

Test matrix: native Arch plus Ubuntu, Debian, Fedora and Kali on x86_64 first; later aarch64 only after image/backend coverage. Exercise rootless IDs, unusual paths, read-only mounts, missing devices, absent GUI, multiple users, direct native manager changes, concurrent installs, interrupted provisioning, disk full, stale locks, invalid image digests, package-script failure, export collision, rollback and service data preservation. Use QEMU-backed integration tests for privileged host operations. Security tests include untrusted archive paths, malformed metadata, forbidden mounts, denied capabilities and attempts to access secrets. Hardware-in-loop testing is required for real GPU and device support; CI alone is insufficient.

## 19. Roadmap and open decisions

| Stage | Deliverable | Exit gate |
|---|---|---|
| 0 | Existing Distrobox/Podman proof | Show foreign CLI and GUI launch without host package DB pollution |
| 1 | Rust environment manager with native and OCI adapters | Create/inspect/enter/exec/remove and durable inventory |
| 2 | Ubuntu/Debian/Fedora/Kali roots | Separate repositories and successful package lifecycle tests |
| 3 | CLI/desktop exports and permission model | Correct collisions, IO/signals, XDG entries, controlled sharing |
| 4 | Recovery and portability | Reconcile interrupted transactions, ZIP manifests/locks, tested restore |
| 5 | Services, development, GPU and headless | Explicit ports/volumes, project mounts, real GPU compatibility tests |
| 6 | Ferox integration and expanded adapters | Profiles, system recovery and cross-version contract tests |
| 7 | Advanced runtime research | Only if benchmarks and compatibility justify complexity |

Open decisions: final Ferox host foundation; exact base-image trust policy and maintenance; default home-sharing policy; supported Podman versions; snapshot backend; release support windows; system/user daemon requirements; standalone distribution support scope; CLI syntax and lock schema; actual graphics and GPU compatibility matrix. The architectural principle of isolated package ownership is the central design decision; the particular runtime implementation remains reviewable.

## 20. Technical references

- [OCI specifications](https://specs.opencontainers.org/) — image, distribution and runtime contracts.
- [Podman documentation](https://docs.podman.io/en/latest/markdown/podman.1.html) — rootless execution, UID mappings and storage constraints.
- [Distrobox](https://distrobox.it/) and [upstream repository](https://github.com/89luca89/distrobox) — practical distro-userland and application export precedent.
- [Bedrock Linux introduction](https://bedrocklinux.org/introduction.html) and [FAQ](https://bedrocklinux.org/faq.html) — deeper multi-distribution filesystem approach and limitations.
- [Flatpak permissions](https://docs.flatpak.org/en/latest/sandbox-permissions.html) — filesystem and sandbox integration precedent.
- [Arch system maintenance](https://wiki.archlinux.org/title/System_maintenance) — native rolling-release consistency.
- [Linux namespaces manual](https://man7.org/linux/man-pages/man7/namespaces.7.html) — kernel isolation primitives.
- [Desktop Entry specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/) and [XDG base directories](https://specifications.freedesktop.org/basedir-spec/latest/) — application export and storage conventions.
- [NVIDIA Container Toolkit documentation](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/) — GPU integration reference; actual platform support must be verified.
- [Btrfs documentation](https://btrfs.readthedocs.io/) — snapshot/storage semantics.
