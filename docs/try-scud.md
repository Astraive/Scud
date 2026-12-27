# Try Scud

From a build to one package of another distribution and back. **Use a machine that you can throw away**, such as a virtual machine: Scud is pre-release and was never tested on a physical computer. The [command line reference](reference/command-line.md) explains every command.

You need an x86_64 Linux system, Git and Rust with rustup, which takes the version from `rust-toolchain.toml`. Work as an ordinary user, not as root.

## Build

```sh
git clone https://github.com/Astraive/Scud.git
cd Scud
cargo build --locked --bin scud
export PATH="$PWD/target/debug:$HOME/.local/bin:$PATH"
scud --version
```

## Look at the native packages

This needs Arch Linux with pacman 7. It changes no package and needs no root. On another system leave it out: `scud list` ends with `target-not-configured` there.

```sh
scud search jq
scud info jq
scud list
```

## Make an environment

This needs [Podman 4.9 or 6.2 without root](decisions/scud-runtime-001.md#what-a-machine-needs). `scud env doctor` changes no setting and names everything that is missing. Go on once it says that the machine is ready.

```sh
scud env doctor
scud env create play --distro ubuntu --release 24.04
scud sources refresh --env play
```

`play` is Ubuntu 24.04 with its own APT. The first image is a download of about 30 MB. `scud install jq --env play` would work now. The next step also makes Ubuntu's packages part of every search.

## Add Ubuntu as a source

This needs `curl`, `gpg` and `gpgv`. The keyring comes from the environment. If you already have a `settings.toml`, the shell does not replace it: add the part from `[[sources]]` on to it yourself, with the full path of the keyring in place of `$HOME`.

```sh
scud exec play -- cat /usr/share/keyrings/ubuntu-archive-keyring.gpg > ~/ubuntu.gpg
mkdir -p ~/.config/scud
set -o noclobber
cat > ~/.config/scud/settings.toml << END
schema = 1

[[sources]]
id = "ubuntu-updates"
ecosystem = "apt"
distribution = "ubuntu"
release = "24.04"
suite = "noble-updates"
origin = "Ubuntu"
arch = "amd64"
repositories = ["main", "universe"]
mirrors = ["http://archive.ubuntu.com/ubuntu"]
keyring = "$HOME/ubuntu.gpg"
END
set +o noclobber
scud sources approve ubuntu-updates
scud sources refresh --source ubuntu-updates
scud search jq
```

`approve` shows the fingerprints of the keys and asks. Compare them with the ones that Ubuntu publishes. The lists are signed, so the mirror needs no HTTPS. The search has Ubuntu's `jq` now, on Arch beside the native one.

## Install, start and remove

```sh
scud install ubuntu-updates:jq
scud export jq --env play --as ubuntu-jq
echo '{"a": [1, 2]}' | ubuntu-jq '.a[1]'
scud exports
scud why jq --env play
```

The plan says that `jq` goes into `play`, with the libraries that it needs there. Nothing happens before you answer `y`. The filter prints `2`. If the host has a `jq`, it is still the one that `jq` starts.

```sh
scud remove jq --env play
scud env remove play --yes
```

The first command also takes `ubuntu-jq` away; `scud unexport ubuntu-jq` would do only that. The second one names the volume with `/home` that it keeps, which `podman volume rm` deletes. Scud's own records stay in `~/.local/share/scud` and `~/.local/state/scud`.

The source and its key are left. If `~/.config/scud/settings.toml` was there before, take only the `ubuntu-updates` part out of it. If you made it for this page, delete it. Then `~/ubuntu.gpg` can go too.

If something was interrupted, `scud history` shows what was started and `scud reconcile` finds out how it ended.
