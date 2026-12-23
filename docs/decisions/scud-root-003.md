# SCUD-ROOT-003: how a root is built

**Decision: a root starts from an image that is approved by digest, is looked at from inside, and only then becomes visible.** It covers SCUD-BOOT-001 to SCUD-BOOT-005 and lives in `crates/scud-runtime`. The [receipt](../../tests/receipts/scud-root-003.md) has the observations.

## Which image

[`images.json`](../../crates/scud-runtime/images.json) is the list of approved images. Each entry names the origin, the tag that was looked up, the digest of the image list and, for each architecture, the digest of the image and the repositories that it may use. It is part of the program and changes only by review.

- **Scud never resolves a tag.** It asks Podman for the list by its digest. Podman checks the list against that digest and the image against the list. Scud then requires both digests, the operating system and the architecture. If the tag leads elsewhere later, nothing changes.
- **An image without an entry is refused before the runtime is asked anything**, also when it already is in the local storage.
- `policy.allowed_sources` in the settings can exclude a distribution. It cannot approve anything.
- A digest fixes the content. It does not prove who published it: Docker Hub's official images carry no signature that Podman could check. The approval is what says that this content is Ubuntu, [Debian](scud-debian-001.md), [Kali](scud-rolling-001.md) or [Fedora](scud-rpm-001.md). Packages are a separate matter; APT checks their signatures inside the root.

## The order

1. The image is approved and the settings permit its source.
2. What interrupted commands left behind is removed.
3. The machine is [ready](scud-runtime-001.md).
4. The environment, the generation, the name of the container and that of the volume are recorded as `provisioning`. Whatever happens next, the record knows what to clean up. The same request ID gets the same root.
5. Podman gets the image and creates the container. Scud checks that it is unprivileged and that nothing of the host is in it: once in what Podman reports, and once in what the kernel says about its first process, because Podman does not report everything.
6. Programs inside the root name its distribution, release, architecture, the versions of its package manager, repositories, keyrings and packages. APT being there proves nothing by itself: three of the four have it.
7. The generation becomes `ready`, together with all of that, in one replacement of one file.

A failure after step 4 removes the container. The data volume goes with it only while the environment never had a usable root, because nobody can have put anything there.

## What the root is

A container that only sleeps, so that programs can be started in it. The image's own entry point never runs. It has no added privileges and cannot gain any, its root is the user outside, it has its own network, and the only things mounted are a volume at `/home` and the [projects that somebody shared](scud-grant-001.md). The proxy settings of the shell are not passed on. The keyrings and repositories are the ones that the image brought; nothing is written to the host's.

The user's `containers.conf` can give every new container devices, capabilities, an open system call filter, mounts or the whole environment of the shell. So Podman does not see that file when Scud works with containers; it only counts for downloading images. Whenever Scud starts a root it also compares the capabilities, the filter, `/dev`, the names of the variables and the mounts of its first process with a fixed list. It reads them in the machine's own `/proc`, because a program that was in the root could have replaced the ones that would answer there. It stops the root if there is more. This is how a `mounts.conf`, which no option turns off, leads to a refusal.

## Removing a root

A finished root is removed with `podman rm` without `--force`. Podman then refuses a running or paused one itself, also when somebody started it a moment before. If that happens, the removal stays `removing` and can be finished later. Only a root that never was finished is removed by force.

If an unfinished root cannot be removed, commands for other environments go on and end with the warning `cleanup-failed`.

## Which repositories

In a root with APT, only the paragraph format with one address and one keyring in `Signed-By` is understood. The address, suites, components and keyring have to be within the approved ones. A one-line entry, `Trusted: yes`, or an APT option that accepts unsigned lists or [leads to other sources](scud-root-005.md#what-a-package-can-be-traced-to) is a reason to refuse the root. Fedora's rules are [its own](scud-rpm-001.md#two-checks).

## Not decided

A user inside the root, desktop integration and network policies. The approved list has to be reviewed again when a distribution publishes a new image; until then a new root starts with the packages of the approved one.
