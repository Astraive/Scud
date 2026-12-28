"""Check Scud's environments with the Podman of this disposable machine:

    python3 tests/foreign-root/run_host.py [distributions|routes|every-root|recovery|repair|runc-only-disposable-approved]

With `distributions`, only the environments that are not Ubuntu's are checked, and with `routes`, only packages that both
the host and an environment have. With `every-root`, only the commands that are about all roots at once, with `recovery`,
only checkpoints and the way back to them, and with `repair`, only failures and what `scud repair` makes of them.

The ordinary suite needs `scud` on the PATH, rootless Podman, crun, runc, skopeo, strace and sudo. It creates two more
users and a small disk, so run it only on a machine that is thrown away, such as a GitHub runner.

The default-runtime runc recovery case is Not run in the ordinary recovery suite. Only use
`runc-only-disposable-approved` after explicit approval of a separately provisioned disposable runc-only host.
It uses the naturally selected default runc rather than crun, never changes the installed runtime, and exits 2 if the case
cannot run.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys

from distributions import check_distributions
from every_root import MARKER, check_every_root
from exports import check_exports, check_fedora_exports
from lifecycle import CREATE, Failed, Lab, check, expect, heading
from packages import check_packages
from recovery import check_recovery, check_runc
from repair import check_repair
from routing import check_routing
from slice import check_slice

ROOT = Path(__file__).resolve().parents[2]
IMAGES = (ROOT / "crates/scud-runtime/images.json", ROOT / "runtimes/oci-podman/tests/fixtures/impostor.json")
ARCHITECTURES = {"amd64": "x86_64", "arm64": "aarch64"}


def shell(script):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True)


def raw(reference):
    """The exact bytes that the registry has for a reference."""
    command = ["skopeo", "inspect", "--raw", "--retry-times", "3", f"docker://{reference}"]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout


def digest(contents):
    return "sha256:" + hashlib.sha256(contents).hexdigest()


def unbuilt(image, platform):
    """Read the repositories of an image that cannot run here. This says nothing about a root made from it."""
    arch = next(name for name, own in ARCHITECTURES.items() if own == platform["arch"])
    is_fedora = image["distribution"] == "fedora"
    place = "/usr/share/dnf5/repos.d" if is_fedora else "/etc/apt/sources.list.d"
    text = shell(f"""set -e
        container=$(podman create --quiet --arch {arch} {image['origin']}@{platform['manifestDigest']} none)
        podman cp $container:{place} - | tar -xO
        podman rm $container > /dev/null
        podman image rm {image['origin']}@{platform['manifestDigest']} > /dev/null""").stdout
    lines = [line for line in text.splitlines() if line.startswith(("URIs: ", "metalink=", "enabled="))]
    if is_fedora:
        # Each repository says after its address whether it is used.
        lines = [address for address, used in zip(lines, lines[1:]) if used == "enabled=1"]
        lines = [line.replace("metalink=", "URIs: ").replace("$releasever", image["release"])
                 .replace("$basearch", platform["arch"]) for line in lines]
    print("     " + "\n     ".join(lines))
    found = {line.split(": ")[1].rstrip("/") for line in lines}
    expect(found == {repository["uri"].rstrip("/") for repository in platform["repositories"]},
           f"the image for {platform['arch']} names the approved repositories")


def pins():
    heading("The approved images against the registry")
    for path in IMAGES:
        for image in json.loads(path.read_text())["images"]:
            index = raw(f"{image['origin']}@{image['indexDigest']}")
            expect(digest(index) == image["indexDigest"], f"{image['origin']}: the list has the approved digest")
            listed = {ARCHITECTURES[entry["platform"]["architecture"]]: entry["digest"]
                      for entry in json.loads(index)["manifests"]
                      if entry["platform"]["architecture"] in ARCHITECTURES and entry["platform"]["os"] == "linux"}
            print(json.dumps(listed, indent=2))
            for platform in image["platforms"]:
                expect(listed[platform["arch"]] == platform["manifestDigest"],
                       f"its entry for {platform['arch']} is the approved one")
                manifest = raw(f"{image['origin']}@{platform['manifestDigest']}")
                expect(digest(manifest) == platform["manifestDigest"], "and so is what that leads to")
                size = sum(layer["size"] for layer in json.loads(manifest)["layers"])
                print(f"     its layers have {size} bytes")
                expect(path != IMAGES[0] or platform["downloadBytes"] == size, "a proposal states that size")
                if platform["arch"] != "x86_64":
                    unbuilt(image, platform)
            now = digest(raw(f"{image['origin']}:{image['tag']}"))
            moved = "still leads to it" if now == image["indexDigest"] else f"leads to {now} today"
            print(f"     the tag {image['tag']} {moved}")


def as_user(name):
    def run(script):
        uid = shell(f"id -u {name}").stdout.strip()
        # Nothing of the runner's own session, whose directories are closed to this user.
        clean = ["env", "-i", "PATH=/usr/local/bin:/usr/bin", f"HOME=/home/{name}", f"XDG_RUNTIME_DIR=/run/user/{uid}"]
        return subprocess.run(["sudo", "-u", name, *clean, "bash", "-c", f"cd; {script}"],
                              capture_output=True, text=True)
    return run


def add_user(name, *commands):
    script = "\n".join(["set -e", f"sudo useradd --create-home {name}", f"sudo loginctl enable-linger {name}",
                        *commands, f"until test -d /run/user/$(id -u {name}); do sleep 0.2; done"])
    done = shell(script)
    if done.returncode:
        raise Failed(done.stderr)
    return as_user(name)


def without_ids(lab):
    heading("A user without subordinate IDs")
    user = add_user("scud-no-ids", "sudo sed -i '/^scud-no-ids:/d' /etc/subuid /etc/subgid")
    trace = "/tmp/scud-no-ids.trace"
    settings = shell("sysctl -a 2>/dev/null | grep -E 'userns|user_namespaces'").stdout
    report = lab.scud("doctor", user)
    print(json.dumps(report, indent=2))
    expect(report["codes"] == ["id-mapping-too-small"] and report["status"] == "rejected",
           "the report names the missing IDs")
    expect(report["payload"]["runtime"]["mapping"] == {"uids": 1, "gids": 1}, "and the one ID that there is")
    traced = lab.scud(CREATE.format("dev"), lambda script: user(f"strace -f -qq -e trace=execve -o {trace} {script}"))
    expect(traced["codes"] == ["id-mapping-too-small"], "creating an environment is refused for the same reason")
    started = [line for line in shell(f"sudo cat {trace}").stdout.splitlines() if "execve(" in line and "= 0" in line]
    programs = sorted({line.split('"')[1] for line in started})
    print("programs started:", *programs)
    expect(not {"sudo", "su", "pkexec", "doas", "run0", "newuidmap", "newgidmap"} & {Path(p).name for p in programs},
           "none of them could add privileges")
    expect(user("test -e ~/.local/share/scud").returncode != 0, "nothing was recorded")
    expect(user("podman ps --all --quiet").stdout == "", "and no container exists")
    expect(shell("sysctl -a 2>/dev/null | grep -E 'userns|user_namespaces'").stdout == settings,
           "the kernel's settings are what they were")


def with_own_disk(name, size, options=""):
    """A user whose Podman has a small file system of its own, and the place of that."""
    disk = f"/mnt/{name}"
    user = add_user(
        name, f"sudo mkdir {disk}", f"sudo truncate --size {size} {disk}.img",
        f"sudo mkfs.ext4 -q {options} {disk}.img", f"sudo mount -o loop {disk}.img {disk}",
        f"sudo install -d -o {name} {disk}/storage",
        f"sudo -u {name} mkdir -p /home/{name}/.config/containers",
        f"printf '[storage]\\ndriver = \"overlay\"\\ngraphroot = \"{disk}/storage\"\\n' | "
        f"sudo -u {name} tee /home/{name}/.config/containers/storage.conf > /dev/null")
    return user, disk


def few_inodes(lab):
    heading("A disk with much room and few files")
    user, disk = with_own_disk("scud-few-inodes", "8G", "-N 4096")
    print(shell(f"df --output=avail,iavail -B1 {disk}").stdout)
    for command in ("doctor", CREATE.format("dev")):
        report = lab.scud(command, user)
        storage = report["payload"]["runtime"]["storage"]
        expect(report["codes"] == ["storage-inodes-low"], f"`{command.split()[0]}` names the missing inodes")
    print(json.dumps(storage, indent=2))
    expect(storage["path"].startswith(disk) and storage["availableBytes"] > storage["requiredBytes"],
           "the bytes alone would do")
    expect(user("test -e ~/.local/share/scud").returncode != 0, "nothing was recorded")
    expect(user("podman ps --all --quiet; podman images --quiet").stdout == "", "no staging root and no image exists")


def main():
    args = sys.argv[1:]
    modes = ("distributions", "routes", "every-root", "recovery", "repair", "runc-only-disposable-approved")
    if len(args) > 1 or (args and args[0] not in modes):
        print("Expected no arguments or one known test mode; no test was started.", file=sys.stderr)
        raise SystemExit(2)
    lab = Lab(shell, shell)
    if args == ["distributions"]:
        check_distributions(lab)
        return
    if args == ["every-root"]:
        # A user whose name and home no report may show.
        check_every_root(Lab(add_user(MARKER), shell))
        return
    if args == ["routes"]:
        check_routing(lab, native=False)
        check_slice(lab, native=False)
        check_exports(lab, native=False)
        check_fedora_exports(lab, native=False)
        return
    if args == ["recovery"]:
        check_recovery(lab)
        check_runc(lab)
        return
    if args == ["runc-only-disposable-approved"]:
        result = check_runc(lab, approved_disposable=True)
        raise SystemExit(0 if result["verdict"] == "Pass" else 2)
    if args == ["repair"]:
        def small():
            user, disk = with_own_disk("scud-small", "6G")
            return Lab(user, shell), disk

        check_repair(lab, small)
        return
    pins()
    check(lab, "virtual-machine", shell("systemd-detect-virt --vm").stdout.strip())
    check_packages(lab)
    without_ids(lab)
    few_inodes(lab)


if __name__ == "__main__":
    try:
        main()
    except Failed as reason:
        raise SystemExit(f"stopped: {reason}") from None
