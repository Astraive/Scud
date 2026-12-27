"""Install, remove and update packages with Scud in a disposable Arch VM:

    python3 tests/proof/run_native.py [lifecycle|repair] --work-dir DIR --scud FILE

`lifecycle` is about changes that end, and a power cut before the first package. `repair` is about a power cut in the
middle of the complete update, and the way on from there.

The guest is the pinned host image of target.json. It is started from an overlay that is thrown away, so every run
begins with the same packages. This is no M0 proof: it uses that image and nothing else of it.
The complete update goes to the later snapshot of update.json, by the SHA-256 of its package lists.
Needs QEMU with KVM, cloud-localds and ssh.
"""
import argparse
import json
from pathlib import Path
import shlex
import subprocess
import time

from run_proof import HERE, SSH_PORT, USER_DATA, Machine, Stop, file_sha256, new_overlay

PREPARE = """echo 'Server = {snapshot}/$repo/os/$arch' | sudo tee /etc/pacman.d/mirrorlist
sudo pacman -Syu --noconfirm
! pacman -Q jq || exit 1
sudo install -m 755 /tmp/scud /usr/local/bin/scud
# The program itself has to survive the power cut. Nothing is synchronized after this.
sync
"""
# pacman waits in this hook after it has taken its lock and before it changes a package.
SLOW_HOOK = """[Trigger]
Operation = Install
Type = Package
Target = jq
[Action]
When = PreTransaction
Exec = /usr/bin/sleep 600
"""
# A repository in the guest, signed by a key of this run. Its one package takes part in the complete update, after a few
# others, and waits there for the power cut. Arch's own packages have no moment that is the same in every run. pacman
# goes by name where no package needs another, so this one comes before the kernel.
LAB = """export LC_ALL=C.UTF-8 GNUPGHOME=/root/gnupg; mkdir -p /srv/lab /root/build
[ -e $GNUPGHOME ] || {{ mkdir -m 700 $GNUPGHOME
    gpg -q --batch --passphrase '' --quick-gen-key 'Scud tests <tests@invalid>' ed25519 sign never
    gpg --batch --export > /root/key
    pacman-key --add /root/key
    pacman-key --lsign-key $(gpg --batch --list-keys --with-colons | awk -F: '/^fpr/ {{print $10; exit}}')
    printf '\\n[lab]\\nServer = file:///srv/lab\\n' >> /etc/pacman.conf; }} > /dev/null 2>&1
cd /root/build
printf '%s\\n' 'pkgname = aa-scud-wait' 'pkgbase = aa-scud-wait' 'pkgver = {version}' 'pkgdesc = Scud test package' 'arch = any' \\
    'size = 1' 'builddate = 1' 'packager = Scud tests' {depends} > .PKGINFO
printf '%s\\n' 'post_upgrade() {{' 'touch /root/waits' 'while [ ! -e /root/go ]; do sleep 1; done' '}}' > .INSTALL
mkdir -p usr/share/aa-scud-wait; echo {version} > usr/share/aa-scud-wait/version
file=/srv/lab/aa-scud-wait-{version}-any.pkg.tar.zst
bsdtar --zstd -cf $file .PKGINFO .INSTALL usr; gpg -q --batch --yes --detach-sign $file
cd /srv/lab; repo-add -q lab.db.tar.gz *.pkg.tar.zst
"""


def expect(condition, claim):
    print(f"{'ok  ' if condition else 'FAIL'} {claim}", flush=True)
    if not condition:
        raise Stop(claim)


class Guest(Machine):
    def copy(self, file, path):
        subprocess.run(["scp", "-q", "-i", self.work / "key", "-P", str(SSH_PORT), "-o", "StrictHostKeyChecking=no",
                        "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", file,
                        f"laboperator@127.0.0.1:{path}"], check=True)

    def fetch(self, path, file):
        """Copies a file that only root may read out of the guest."""
        with file.open("wb") as handle:
            subprocess.run(["ssh", "-i", self.work / "key", "-p", str(SSH_PORT), "-o", "StrictHostKeyChecking=no",
                            "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", "laboperator@127.0.0.1",
                            f"sudo cat {path}"], check=True, stdout=handle)

    def cut_power(self):
        self.kill()
        for user in ("laboperator", "scudlab"):
            subprocess.run(["ssh", "-O", "exit", "-o", f"ControlPath={self.work}/ssh-%r", f"{user}@127.0.0.1"],
                           stderr=subprocess.DEVNULL, check=False)
            (self.work / f"ssh-{user}").unlink(missing_ok=True)

    def scud(self, command, user="laboperator"):
        prefix = "sudo " if user == "laboperator" else ""
        done = self.ssh(user, f"{prefix}/usr/local/bin/scud {command} --json", check=False)
        if not done.stdout:
            raise Stop(f"scud {command} printed no result, exit {done.returncode}: {done.stderr}")
        result = json.loads(done.stdout)
        return result | {"exit": done.returncode, "code": next((d["code"] for d in result["diagnostics"]), None)}

    def packages(self):
        rows = {}
        for reason, option in (("explicit", "-Qe"), ("dependency", "-Qd")):
            for line in self.operator(f"pacman {option}").splitlines():
                name, version = line.split()
                rows[name] = (version, reason)
        return rows

    def facts(self):
        """What a package change must not touch: enabled services, the boot files and the kernel."""
        return self.operator("systemctl list-unit-files --state=enabled --no-legend | sort; "
                             "sudo find /boot -type f -exec sha256sum {} + | sort; uname -r; cat /proc/sys/kernel/random/boot_id")


def at_terminal(answer, early=""):
    """A person at a terminal, which script(1) makes. `early` is typed before the plan is there."""
    typed = "until sudo grep -aqs 'Apply this plan' /tmp/typescript; do sleep 0.2; done; sleep 1; echo " + answer
    return (f"sudo rm -f /tmp/typescript; ({early}{typed}) | "
            "sudo script -qefc '/usr/local/bin/scud install jq' /tmp/typescript")


def lifecycle(guest):
    baseline, facts = guest.packages(), guest.facts()
    print(guest.operator("cat /etc/os-release | head -3; uname -r; systemd-detect-virt; pacman --version | grep Pacman; scud --version"))
    plan = guest.scud("install jq", user="scudlab")["payload"]["plan"]
    names = [(a["name"], a["reason"]) for a in plan["actions"]]
    expect(names == [("oniguruma", "dependency"), ("jq", "explicit")], f"an ordinary user sees the plan {names}")
    denied = guest.scud(f"install jq --plan {plan['id']}", user="scudlab")
    expect((denied["exit"], denied["code"]) == (4, "permission-denied"), "that user may not apply it")
    expect(guest.packages() == baseline, "no package changed yet")

    refused = guest.ssh("laboperator", at_terminal("n"), check=False)
    expect("Apply this plan? [y/N]" in refused.stdout and refused.returncode == 2 and guest.packages() == baseline,
           "answering no changes nothing")
    refused = guest.ssh("laboperator", at_terminal("n", early="echo y; "), check=False)
    expect(refused.returncode == 2 and guest.packages() == baseline, "a yes typed before the plan was shown does not count")
    print(guest.operator(at_terminal("y")))
    versions = {a["name"]: (a["afterVersionRaw"], a["reason"]) for a in plan["actions"]}
    expect(guest.packages() == baseline | versions, "answering yes installs exactly the two packages of the plan")
    expect(guest.user("echo '{\"lab\":7}' | jq .lab").strip() == "7", "the test account can run jq")
    [receipt] = guest.scud("history")["payload"]["operations"]
    expect(receipt["outcome"]["state"] == "succeeded" and receipt["approval"]["method"] == "prompt"
           and receipt["plan"]["id"] == plan["id"], "the receipt names the plan that the ordinary user had seen")
    expect(guest.facts() == facts, "services, boot files and kernel are the same, without a restart")

    preview = guest.scud("remove jq")["payload"]["plan"]
    expect(preview["leftovers"]["unneeded"] == ["oniguruma"] and len(preview["actions"]) == 1,
           "a removal suggests oniguruma and does not include it")
    removed = guest.scud(f"remove jq --plan {preview['id']}")
    expect(removed["exit"] == 0 and guest.packages() == baseline | {"oniguruma": versions["oniguruma"]},
           "only jq is gone")
    again = guest.scud(f"remove jq --plan {preview['id']}")
    expect((again["exit"], again["payload"]["receipt"]["outcome"]["state"]) == (3, "unchanged"),
           "removing it again changes nothing and has its own receipt")
    rest = guest.scud("remove oniguruma")["payload"]["plan"]["id"]
    expect(guest.scud(f"remove oniguruma --plan {rest}")["exit"] == 0 and guest.packages() == baseline,
           "the guest has its first packages again")


def power_cut(guest):
    """Start an installation that will not end. The caller cuts the power."""
    guest.operator(f"echo {shlex.quote(SLOW_HOOK)} | sudo install -Dm 644 /dev/stdin /etc/pacman.d/hooks/slow.hook")
    plan = guest.scud("install jq")["payload"]["plan"]["id"]
    guest.operator(f"sudo systemd-run --quiet --unit scud-lab /usr/local/bin/scud install jq --plan {plan}")
    deadline = time.monotonic() + 60
    while "sleep 600" not in guest.operator("ps -eo args"):
        if time.monotonic() > deadline:
            raise Stop("pacman did not reach the hook")
        time.sleep(1)
    return plan


def after_power_cut(guest, plan, baseline):
    history = guest.scud("history")["payload"]["operations"]
    receipt = history[-1]
    expect(receipt["plan"]["id"] == plan and receipt["outcome"] is None and receipt["completion"] is None,
           "after the power cut the record names the plan and no result")
    # pacman does not synchronize its lock file, so whether it is still there is left to chance.
    # The Arch root checks the case with a lock every time.
    locked = guest.operator("test -e /var/lib/pacman/db.lck && echo yes || echo no").strip() == "yes"
    print(f"pacman's lock file survived the power cut: {locked}")
    if locked:
        expect(guest.scud("reconcile")["code"] == "backend-busy", "nothing is decided while the lock exists")
        guest.operator("sudo rm /var/lib/pacman/db.lck")
    guest.operator("sudo rm -f /etc/pacman.d/hooks/slow.hook")
    fresh = guest.scud("install jq")["payload"]["plan"]["id"]
    expect(guest.scud(f"install jq --plan {fresh}")["code"] == "operation-unresolved",
           "a new change waits for the open one, with or without pacman's lock")
    # Nor does it synchronize its log, which has the start of the hook if that line reached the disk.
    begun = "running 'slow.hook'" in guest.operator("cat /var/log/pacman.log")
    [found] = guest.scud("reconcile")["payload"]["operations"]
    expect(found["outcome"]["changes"] == [] and guest.packages() == baseline
           and found["outcome"]["state"] == ("needs-repair" if begun else "not-applied"),
           f"no package had changed: {found['outcome']['state']}, because the log of pacman "
           f"{'shows' if begun else 'does not show'} that a hook was started")
    done = guest.scud(f"install jq --plan {fresh}")
    # A mirror that does not answer and a file that the power cut damaged look the same without this.
    print(json.dumps(done["diagnostics"], indent=2))
    expect(done["exit"] == 0 and "jq" in guest.packages(), "then the installation works")


def system_update(guest):
    """The whole system to a later snapshot of Arch. The recovery is the image: the overlay is thrown away."""
    cohort = json.loads((HERE / "update.json").read_text())

    def digests(directory):
        rows = [line.split() for line in guest.operator(f"sha256sum {directory}/*.db").splitlines()]
        return {Path(path).stem: digest for digest, path in rows}

    def native():
        return guest.operator("sudo find /var/lib/pacman /var/log/pacman.log -type f -exec sha256sum {} + | sort")

    mirror = f"Server = {cohort['packageSnapshot']}/$repo/os/$arch"
    guest.operator(f"echo {shlex.quote(mirror)} | sudo tee /etc/pacman.d/mirrorlist")
    before, untouched = guest.packages(), native()
    print(json.dumps(guest.scud("sources refresh")["payload"], indent=2))
    lists = digests("/var/lib/scud/lists/native/sync")
    print(json.dumps(lists, indent=2))
    expect(native() == untouched, "after the fetch, pacman's lists, packages and log are the same")
    expect(lists == cohort["packageLists"], "the fetched lists are the pinned ones")
    plan = guest.scud("update", user="scudlab")["payload"]["plan"]
    for action in plan["actions"]:
        print(f"  {action['effect']} {action['name']} {action['beforeVersionRaw']} -> {action['afterVersionRaw']}")
    selected = guest.operator(
        "rm -rf /tmp/other; mkdir /tmp/other; ln -s /var/lib/pacman/local /tmp/other/local;"
        "cp -r /var/lib/scud/lists/native/sync /tmp/other; pacman --dbpath /tmp/other -Sup --print-format '%n %v %h'")
    expect(sorted(selected.splitlines()) == sorted(f"{a['name']} {a['afterVersionRaw']} {a['artifact']['sha256']}"
                                                   for a in plan["actions"] if a["artifact"]) != [],
           f"an ordinary user sees the plan for {len(plan['actions'])} packages, and pacman by itself selects the same files")
    expect((guest.packages(), native()) == (before, untouched), "no package changed yet")

    result = guest.scud(f"update --plan {plan['id']}")
    # Without a receipt the reason is only here, for example a mirror that did not answer.
    print(json.dumps(result["diagnostics"], indent=2))
    receipt = result["payload"]["receipt"]
    print(json.dumps({key: receipt[key] for key in ("completion", "outcome")}, indent=2))
    after = guest.packages()
    planned = {a["name"]: (a["afterVersionRaw"], a["reason"]) for a in plan["actions"] if a["effect"] != "remove"}
    removed = {a["name"] for a in plan["actions"] if a["effect"] == "remove"}
    expect(result["exit"] == 0 and after == {n: row for n, row in (before | planned).items() if n not in removed},
           "the approved update is made, and the packages are exactly the planned ones")
    expect({(c["after"] or c["before"])["name"] for c in receipt["outcome"]["changes"]} == set(planned) | removed,
           "the receipt accounts for each of them")
    expect(digests("/var/lib/pacman/sync") == cohort["packageLists"] and not guest.operator("pacman -Qu || true"),
           "pacman has the lists of the plan, and nothing is outdated")
    pending = guest.operator("sudo find /etc -name '*.pacnew' -newer /etc/pacman.d/mirrorlist").split()
    expect(sorted(receipt["completion"]["newConfiguration"]) == sorted(pending),
           f"every configuration file that waits for a decision is in the receipt: {pending}")
    return after


def half_an_update(guest):
    """Start the complete update and stop in the middle of it. The caller cuts the power.

    Returns the plan, the packages before and at that moment, and what QEMU needs to start this guest again.
    """
    def lab(version, depends=()):
        script = LAB.format(version=version, depends=" ".join(f"'depend = {name}'" for name in depends))
        guest.operator(f"echo {shlex.quote(script)} | sudo bash -eu")

    lab("1-1")
    guest.operator("sudo pacman -Sy --noconfirm aa-scud-wait")
    cohort = json.loads((HERE / "update.json").read_text())
    mirror = f"Server = {cohort['packageSnapshot']}/$repo/os/$arch"
    guest.operator(f"echo {shlex.quote(mirror)} | sudo tee /etc/pacman.d/mirrorlist")
    guest.scud("sources refresh")
    first = [a["name"] for a in guest.scud("update")["payload"]["plan"]["actions"] if a["name"] != "linux"][:3]
    expect(first, f"the update has the kernel and {', '.join(first)}")
    lab("2-1", first)
    guest.scud("sources refresh")
    before = guest.packages()
    plan = guest.scud("update")["payload"]["plan"]
    print(json.dumps({a["name"]: [a["beforeVersionRaw"], a["afterVersionRaw"]] for a in plan["actions"]}))
    print(f"an update of {len(plan['actions'])} packages, which waits after {', '.join(first)}")
    # As a rescue system has it, for the case that the guest has no kernel of its own afterwards.
    kernel, initrd = guest.work / "vmlinuz", guest.work / "initrd"
    guest.fetch("/boot/vmlinuz-linux", kernel)
    guest.fetch("/boot/initramfs-linux.img", initrd)
    line = guest.operator("sed 's/BOOT_IMAGE=[^ ]* //' /proc/cmdline").strip()
    guest.operator(f"sudo systemd-run --quiet --unit scud-lab /usr/local/bin/scud update --plan {plan['id']}")
    deadline = time.monotonic() + 600
    while guest.operator("sudo test -e /root/waits && echo yes || true").strip() != "yes":
        if time.monotonic() > deadline:
            raise Stop("pacman did not reach the package that waits")
        time.sleep(1)
    now = guest.packages()
    expect(now["linux"] == before["linux"] and now["aa-scud-wait"][0] == "2-1", "some packages are new, and the kernel is not")
    # pacman does not synchronize what it unpacks. Without this the disk could have any moment before this one, also one
    # in the middle of a package. `tests/arch-root/faults.py` shows what Scud says to that.
    guest.operator("sync")
    # Before the first package, a hook of mkinitcpio deletes the kernel that the update replaces. The last one brings the
    # new one. In between the machine has none, whoever started pacman.
    options = ()
    if guest.operator("test -e /boot/vmlinuz-linux && echo there || echo gone").strip() == "gone":
        print("there is no kernel in /boot now, so the guest gets the one of before from outside")
        options = ("-kernel", kernel, "-initrd", initrd, "-append", line)
    return plan, before, now, options


def after_half_an_update(guest, plan, before, now):
    expect(guest.packages() == now, "after the power cut pacman has the packages of that moment")
    left = guest.scud("history")["payload"]["operations"][-1]
    expect((left["plan"]["id"], left["outcome"]) == (plan["id"], None), "the operation is in the record, without an outcome")
    expect(guest.scud("repair")["code"] == "operation-unresolved", "a repair needs to know what happened first")
    expect(guest.scud("reconcile")["code"] == "backend-busy", "pacman's lock was left behind, and Scud does not remove it")
    guest.operator("sudo rm /var/lib/pacman/db.lck")
    [found] = guest.scud("reconcile")["payload"]["operations"]
    outcome = found["outcome"]
    changed = {(c["after"] or c["before"])["name"] for c in outcome["changes"]}
    expect(outcome["state"] == "needs-repair" and changed == {n for n in {*before, *now} if before.get(n) != now.get(n)},
           f"it needs repair, and the record has each changed package: {sorted(changed)}")

    guest.operator("sudo touch /root/go")
    shown = guest.scud("repair", user="scudlab")["payload"]
    effects = {}
    for action in shown["plan"]["actions"]:
        effects.setdefault(action["effect"], []).append(action["name"])
    print(json.dumps({effect: len(names) for effect, names in effects.items()}), sorted(effects["reinstall"]))
    expect(shown["repairs"] == [found["operationId"]] and set(effects["reinstall"]) == changed & set(now),
           "an ordinary user sees a plan that installs these again and goes on with the rest")
    planned = {a["name"] for a in plan["actions"]}
    expect(planned == {a["name"] for a in shown["plan"]["actions"]}, "together they are the packages of the update")
    done = guest.scud(f"repair --plan {shown['plan']['id']}")
    print(json.dumps(done["diagnostics"], indent=2))
    receipt = done["payload"]["receipt"]
    expect(done["exit"] == 0 and receipt["repairs"] == [found["operationId"]], "one approved repair ends as planned")
    wanted = {a["name"]: a["afterVersionRaw"] for a in plan["actions"] if a["effect"] != "remove"}
    after = guest.packages()
    expect(all(after[name][0] == version for name, version in wanted.items()), "with the versions of the first plan")
    names = " ".join(wanted)
    expect(not guest.operator("pacman -Qu || true") and not guest.operator(f"sudo pacman -Qkq {names} || true"),
           "`pacman -Qu` and `pacman -Qk` have nothing to say")
    altered = guest.operator(f"sudo pacman -Qkk {names} 2>&1 | grep -E 'SHA256|Size mismatch' | grep -v 'backup file' || true")
    print(altered)
    expect(not altered, "every file has the contents of its package")
    guest.operator("test -e /boot/vmlinuz-linux")
    return after


def after_restart(guest, packages):
    expect(guest.packages() == packages, "after a restart the system has the same packages")
    kernel = guest.operator("uname -r").strip()
    expect(kernel.replace("-arch", ".arch") == packages["linux"][0], f"it runs the updated kernel {kernel}")
    expect(guest.scud("update")["status"] == "unchanged", "there is nothing left to update")
    receipt = guest.scud("history")["payload"]["operations"][-1]
    expect(receipt["plan"]["change"] in ("update", "repair") and receipt["outcome"]["state"] == "succeeded",
           "the record is still there")
    expect(guest.scud("repair")["status"] == "unchanged", "and there is nothing to repair")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("part", nargs="?", choices=("lifecycle", "repair"), default="lifecycle")
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--scud", type=Path, required=True)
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
    overlay = work / "native.qcow2"
    new_overlay(overlay, image)
    guest = Guest(work, overlay)
    try:
        guest.copy(args.scud, "/tmp/scud")
        print(guest.operator(PREPARE.format(snapshot=target["packageSnapshot"])))
        if args.part == "repair":
            *moment, options = half_an_update(guest)
            guest.cut_power()
            guest = Guest(work, overlay, options=options)
            packages = after_half_an_update(guest, *moment)
        else:
            baseline = guest.packages()
            lifecycle(guest)
            plan = power_cut(guest)
            guest.cut_power()
            guest = Guest(work, overlay)
            after_power_cut(guest, plan, baseline)
            packages = system_update(guest)
        guest.shut_down()
        guest = Guest(work, overlay)
        after_restart(guest, packages)
        guest.shut_down()
    except Stop:
        # What a guest that does not start has to say.
        print("\n".join((work / "serial.log").read_text(errors="replace").splitlines()[-80:]))
        raise
    finally:
        guest.kill()
    expect(file_sha256(image) == target["imageSha256"], "the image is unchanged; the overlay is thrown away")


if __name__ == "__main__":
    try:
        main()
    except Stop as reason:
        raise SystemExit(f"stopped: {reason}") from None
