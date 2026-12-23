# SCUD-ROOT-003: how a root is built

**Decision: a root starts from an image that is approved by digest, is looked at from inside, and only then becomes visible.** It covers SCUD-BOOT-001 to SCUD-BOOT-005 and lives in `crates/scud-runtime`. The [receipt](../../tests/receipts/scud-root-003.md) has the observations.

## Which image

[`images.json`](../../crates/scud-runtime/images.json) is the list of approved images. Each entry names the origin, the tag that was looked up, the digest of the image list and, for each architecture, the digest of the image and the repositories that it may use. It is part of the program and changes only by review.

- **Scud never resolves a tag.** It asks Podman for the list by its digest. Podman checks the list against that digest and the image against the list. Scud then requires both digests, the operating system and the architecture. If the tag leads elsewhere later, nothing changes.
- **An image without an entry is refused before the runtime is asked anything**, also when it already is in the local storage.
- `policy.allowed_sources` in the settings can exclude `ubuntu`. It cannot approve anything.
- A digest fixes the content. It does not prove who published it: Docker Hub's official images carry no signature that Podman could check. The approval is what says that this content is Ubuntu. Packages are a separate matter; APT checks their signatures inside the root.

## The order

1. The image is approved and the settings permit its source.
2. What interrupted commands left behind is removed.
3. The machine is [ready](scud-runtime-001.md).
4. The environment, the generation, the name of the container and that of the volume are recorded as `provisioning`. Whatever happens next, the record knows what to clean up. The same request ID gets the same root.
5. Podman gets the image and creates the container. Scud checks that it is unprivileged and that nothing of the host is in it.
6. Programs inside the root name its distribution, release, architecture, APT and dpkg versions, repositories, keyrings and packages. APT being there proves nothing by itself: Debian has it too.
7. The generation becomes `ready`, together with all of that, in one replacement of one file.

A failure after step 4 removes the container. The data volume goes with it only while the environment never had a usable root, because nobody can have put anything there.

## What the root is

A container that only sleeps, so that programs can be started in it. The image's own entry point never runs. It has no added privileges and cannot gain any, its root is the user outside, it has its own network, and the only thing mounted is a volume at `/home`. The proxy settings of the shell are not passed on. The keyrings and repositories are the ones that the image brought; nothing is written to the host's.

## Which repositories

Only the paragraph format with one address and one keyring in `Signed-By` is understood. The address, suites, components and keyring have to be within the approved ones. A one-line entry, `Trusted: yes`, or an APT option that accepts unsigned lists is a reason to refuse the root.

## Not decided

Other distributions, a user inside the root, starting programs in it, installing packages, desktop integration and network policies. The approved list has to be reviewed again when Ubuntu publishes a new image; until then a new root starts with the packages of the approved one.
