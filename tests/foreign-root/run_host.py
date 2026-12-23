"""Check Scud's environments with the Podman of this disposable machine: python3 tests/foreign-root/run_host.py

Needs `scud` on the PATH, rootless Podman, skopeo, strace and sudo. It creates two more users and a small disk, so run
it only on a machine that is thrown away, such as a GitHub runner.
"""
import hashlib
import json
from pathlib import Path
import subprocess

from lifecycle import CREATE, Failed, Lab, check, expect, heading

ROOT = Path(__file__).resolve().parents[2]
IMAGES = (ROOT / "crates/scud-runtime/images.json",)
ARCHITECTURES = {"amd64": "x86_64", "arm64": "aarch64"}


def shell(script):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True)


def raw(reference):
    """The exact bytes that the registry has for a reference."""
    command = ["skopeo", "inspect", "--raw", "--retry-times", "3", f"docker://{reference}"]
    return subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout


def digest(contents):
    return "sha256:" + hashlib.sha256(contents).hexdigest()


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
            now = digest(raw(f"{image['origin']}:{image['tag']}"))
            moved = "still leads to it" if now == image["indexDigest"] else f"leads to {now} today"
            print(f"     the tag {image['tag']} {moved}")
    for tag in ("docker.io/library/debian:12",):
        index = raw(tag)
        print(f"{tag} leads to {digest(index)}:")
        print(json.dumps(json.loads(index), indent=2))


def as_user(name):
    def run(script):
        uid = shell(f"id -u {name}").stdout.strip()
        command = f"cd; export XDG_RUNTIME_DIR=/run/user/{uid}; {script}"
        return subprocess.run(["sudo", "-u", name, "-H", "bash", "-c", command], capture_output=True, text=True)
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


def few_inodes(lab):
    heading("A disk with much room and few files")
    disk = "/mnt/scud-few-inodes"
    user = add_user(
        "scud-few-inodes", f"sudo mkdir {disk}", "sudo truncate --size 8G /mnt/few-inodes.img",
        "sudo mkfs.ext4 -q -N 4096 /mnt/few-inodes.img", f"sudo mount -o loop /mnt/few-inodes.img {disk}",
        f"sudo install -d -o scud-few-inodes {disk}/storage",
        "sudo -u scud-few-inodes mkdir -p /home/scud-few-inodes/.config/containers",
        f"printf '[storage]\\ndriver = \"overlay\"\\ngraphroot = \"{disk}/storage\"\\n' | "
        "sudo -u scud-few-inodes tee /home/scud-few-inodes/.config/containers/storage.conf > /dev/null")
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
    lab = Lab(shell, shell)
    pins()
    check(lab, "virtual-machine", shell("systemd-detect-virt --vm").stdout.strip())
    without_ids(lab)
    few_inodes(lab)


if __name__ == "__main__":
    try:
        main()
    except Failed as reason:
        raise SystemExit(f"stopped: {reason}") from None
