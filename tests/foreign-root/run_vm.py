"""Check Scud's environments in a disposable Arch VM:

    python3 tests/foreign-root/run_vm.py PART --work-dir DIR --scud FILE --podman-tests FILE

`roots` is about environments and the packages in them. `routes` is about packages that the host and an environment
have, from the choice of a source to the command on the host. Each is about half of the work, for a machine of its own.
`every-root` is about the commands that go through the host and all environments. `recovery` is about checkpoints and
the way back, also after the machine lost its power. `repair` is about the other way, with the root's own package
manager, after the same accident.

The guest is the pinned host image of tests/proof/target.json with the Podman of the pinned package snapshot. Every
result is about that virtual machine. Needs QEMU with KVM, cloud-localds and ssh.
"""
import argparse
import json
from pathlib import Path
import shlex
import subprocess
import sys

from distributions import DEBIAN, FEDORA, KALI, UBUNTU, check_distributions
from every_root import check_with_host
from exports import check_exports, check_fedora_exports
from freshness import check_freshness
from lifecycle import Failed, Lab, check, expect, heading
from packages import check_packages
import recovery
import repair
from routing import check_routing
from slice import check_slice

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "proof"))
from run_proof import HERE, SSH_PORT, USER_DATA, Machine, Stop, file_sha256, new_overlay  # noqa: E402

PREPARE = """echo 'Server = {snapshot}/$repo/os/$arch' | sudo tee /etc/pacman.d/mirrorlist
sudo pacman -Syu --noconfirm --needed podman crun runc
sudo install -m 755 /tmp/scud /tmp/podman-tests /usr/local/bin/
"""


def copy(work, files):
    subprocess.run(["scp", "-q", "-i", work / "key", "-P", str(SSH_PORT), "-o", "StrictHostKeyChecking=no",
                    "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", *files,
                    "laboperator@127.0.0.1:/tmp/"], check=True)


def roots(lab):
    heading("The adapter's tests against this Podman")
    done = lab.user("podman-tests --ignored --test-threads 1 --nocapture 2>&1")
    print(done.stdout)
    expect(done.returncode == 0, "all of them pass")
    check(lab, "virtual-machine", "kvm")
    check_packages(lab)
    check_distributions(lab)


def routes(lab):
    # The lists of the host's pacman are the pinned ones, fetched with its update.
    check_routing(lab, native=True)
    check_slice(lab, native=True)
    check_exports(lab, native=True)
    check_fedora_exports(lab, native=True)
    # The last one, because it changes the clock of the machine.
    check_freshness(lab)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("part", choices=("roots", "routes", "every-root", "recovery", "repair"))
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--scud", type=Path, required=True)
    parser.add_argument("--podman-tests", type=Path, required=True)
    args = parser.parse_args()
    work = args.work_dir.resolve()
    target = json.loads((HERE / "target.json").read_text())["host"]
    image = work / "image/host.qcow2"
    image.parent.mkdir(parents=True, exist_ok=True)
    if not image.exists():
        subprocess.run(["curl", "-fsSL", "--proto", "=https", "--retry", "3", "-o", image, target["image"]], check=True)
    if file_sha256(image) != target["imageSha256"]:
        raise Stop("the image is not the pinned one")
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "scud-lab", "-f", work / "key"], check=True)
    (work / "user-data").write_text(USER_DATA.format(key=(work / "key.pub").read_text().strip()))
    (work / "meta-data").write_text("instance-id: scud-lab\nlocal-hostname: scud-lab\n")
    subprocess.run(["cloud-localds", work / "seed.img", work / "user-data", work / "meta-data"], check=True)
    overlay = work / "foreign-root.qcow2"
    new_overlay(overlay, image)

    machine = Machine(work, overlay)
    try:
        for file, name in ((args.scud, "scud"), (args.podman_tests, "podman-tests")):
            (work / name).write_bytes(file.read_bytes())
        copy(work, [work / "scud", work / "podman-tests"])
        print(machine.operator(PREPARE.format(snapshot=target["packageSnapshot"])).splitlines()[-1])
        machine.shut_down()
        # The upgrade brought another kernel.
        machine = Machine(work, overlay)
        packages = machine.operator("uname -r; pacman -Q podman crun runc linux").splitlines()
        print(*packages, sep="\n")
        expect(f"podman {target['tools']['podman']}" in packages, "Podman is the pinned one")

        def run(user):
            return lambda script: machine.ssh(user, "bash -lc " + shlex.quote(script), check=False)

        def cut_power():
            # What the guest has not written to its disk is lost. This says nothing about the cache of a real disk.
            machine.kill()
            for file in work.glob("ssh-*"):
                file.unlink()
            return Machine(work, overlay)

        lab = Lab(run("scudlab"), run("laboperator"))
        if args.part == "routes":
            routes(lab)
        elif args.part == "every-root":
            check_with_host(lab)
        elif args.part == "recovery":
            recovery.check_recovery(lab, others=())
            recovery.native(lab)
            subject, before = recovery.before_power_cut(lab)
            machine = cut_power()
            kept = recovery.after_power_cut(subject, before)
            machine = cut_power()
            recovery.after_second_cut(subject, kept)
        elif args.part == "repair":
            native = lab.operator("pacman -Q").stdout
            for distribution in (UBUNTU, FEDORA, DEBIAN, KALI):
                subject, before = repair.before_power_cut(lab, distribution)
                machine = cut_power()
                repair.after_power_cut(subject, before, native)
        else:
            roots(lab)
        machine.shut_down()
        if args.part == "roots":
            heading("The same machine without KVM: every instruction is emulated")
            machine = Machine(work, overlay, accelerator="tcg", processor="max")
            report = lab.scud("doctor")["payload"]["runtime"]
            print(json.dumps(report["host"], indent=2))
            expect((report["host"]["kind"], report["host"]["technology"]) == ("virtual-machine", "qemu"),
                   "the report calls it a guest of the QEMU emulator, never a physical machine")
            machine.shut_down()
    finally:
        machine.kill()
    expect(file_sha256(image) == target["imageSha256"], "the image is unchanged; the overlay is thrown away")


if __name__ == "__main__":
    try:
        main()
    except (Failed, Stop) as reason:
        raise SystemExit(f"stopped: {reason}") from None
