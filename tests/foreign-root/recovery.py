"""Checkpoints and the way back: what Podman really stores, what survives a kill, and what a restored root is like.

Podman and each distribution's own package manager are asked directly, and not only Scud.
"""
import json
import re
import shlex
import time

from distributions import APT, DEBIAN, FEDORA, KALI, UBUNTU
from lifecycle import LABEL, Failed, expect, heading
from packages import Packages

IMAGES = f"podman images --filter label={LABEL} --quiet --no-trunc"
# The version that the distribution offers is newer.
OLD_HELLO = """set -e; mkdir -p /root/hello/DEBIAN; cd /root
    printf 'Package: hello\\nVersion: 1.0\\nArchitecture: amd64\\nMaintainer: x\\nDescription: x\\n' > hello/DEBIAN/control
    dpkg-deb --build hello > /dev/null; dpkg -i hello.deb > /dev/null; rm -r hello hello.deb"""


# Installs a small package from Fedora's first repository although there is an update of it.
OLD_PACKAGE = """offers() { dnf5 --quiet repoquery --repo=$1 --latest-limit=1 --arch=x86_64,noarch \\
        --queryformat '%{name} %{evr} %{downloadsize}\\n' | LC_ALL=C sort -u -k 1,1; }
    offers fedora > /root/old; offers updates > /root/new
    LC_ALL=C join /root/old /root/new | while read -r name old size new _; do
        test "$old" = "$new" || echo "$size $name"
    done | sort -n | head -20 > /root/small
    while read -r _ name; do
        rpm --quiet -q $name && continue
        dnf5 --assumeyes --quiet --repo=fedora install $name > /dev/null 2>&1 < /dev/null && rpm -q $name && exit
    done < /root/small; exit 1"""


class Subject(Packages):
    """An environment that shares a directory, with a marker in every place that matters."""

    def __init__(self, lab, distribution):
        self.lab, self.distribution, self.name = lab, distribution, distribution.name
        self.shared = lab.text(f"mkdir -p ~/shared-{self.name}; cd ~/shared-{self.name}; echo outside > marker; pwd -P")
        created = lab.scud(f"{distribution.create} --share project={self.shared} --yes")
        if created["status"] != "success":
            print(json.dumps(created, indent=2))
        expect(created["status"] == "success", f"an environment with {self.name} {distribution.release}")
        self.moved_on()
        self.inside("echo home > /home/marker; echo opt > /opt/marker; mkdir /opt/kept; echo root > /root/marker")
        if distribution.inventory == APT["inventory"]:
            self.inside(OLD_HELLO)
        else:
            print("     " + self.inside(OLD_PACKAGE))
        refreshed = self.scud("sources refresh")
        expect(refreshed["status"] == "success", "its package lists are here")

    def moved_on(self):
        self.environment = self.lab.environment(self.name)
        self.root = self.environment["generations"][self.environment["current"] - 1]["root"]

    def native(self):
        """The packages as the root's own package manager lists them."""
        return self.inside(self.distribution.inventory)

    def checkpoints(self):
        return self.lab.environment(self.name)["checkpoints"]

    def rollback(self, arguments):
        done = self.lab.user(f"scud rollback {arguments} --json")
        result = json.loads(done.stdout)
        result["codes"] = [diagnostic["code"] for diagnostic in result["diagnostics"]]
        result["progress"] = done.stderr
        return result

    def back(self, reference):
        started = time.monotonic()
        result = self.rollback(f"{reference} --yes")
        if result["status"] != "success":
            print(json.dumps(result["diagnostics"], indent=2), result["progress"])
        expect(result["status"] == "success", f"`scud rollback {reference}` goes back")
        print(f"     after {time.monotonic() - started:.1f} seconds")
        self.moved_on()

    def is_as_before(self, before, moment):
        now = self.native()
        if now != before:
            print("\n".join(sorted(set(now.splitlines()) ^ set(before.splitlines()))))
        expect(now == before, f"{moment}, its own package manager lists exactly the packages of before")
        expect(self.state() == "ready", "and the environment is ready")
        expect(self.lab.text(f"scud exec {self.name} -- cat /opt/marker") == "opt", "a program in it runs")


def stored(subject, checkpoint, before):
    """Reads a checkpoint with Podman itself."""
    image = checkpoint["image"]
    print(json.dumps({**checkpoint, "inventory": len(checkpoint["inventory"])}, indent=2))
    script = f"""set -e; place=$(podman image mount {image})
        cd $place; echo "opt $(cat opt/marker)"; echo "root $(cat root/marker)"; echo "home $(find home -name marker | wc -l) $(ls -A home)"
        echo "projects $(find projects -type f 2> /dev/null | wc -l)"; podman image unmount {image} > /dev/null"""
    found = subject.lab.text("podman unshare sh -c " + shlex.quote(script)).splitlines()
    print("     " + "\n     ".join(found))
    # Ubuntu's own image has a directory in /home.
    expect(found[:2] == ["opt opt", "root root"] and found[2].startswith("home 0") and found[3] == "projects 0",
           "Podman finds the files of the root in it, and nothing of /home or the shared directory")
    listed = subject.lab.text(f"podman run --rm --network none --entrypoint /bin/sh {image} -c "
                              + shlex.quote(subject.distribution.inventory))
    expect(listed == before, "and its package manager lists the old packages")
    inspected = json.loads(subject.lab.text(f"podman image inspect {image}"))[0]
    expect(checkpoint["stored"]["digest"] == f"sha256:{inspected['Id']}", "the record names exactly this content")
    expect(inspected["Config"]["Labels"][LABEL] == subject.environment["environmentId"],
           "which carries the mark of its environment")


def there_and_back(subject):
    heading(f"{subject.name}: update, and back")
    lab, host = subject.lab, subject.lab.host()
    before = subject.native()
    shown = subject.scud("update --dry-run")["payload"]["recovery"]
    print(json.dumps(shown))
    project = "/projects/" + subject.shared.rsplit("/", 1)[1]
    expect(shown["kind"] == "checkpoint" and shown["excluded"] == ["/home", project] and shown["bytes"] > 0
           and "problems" not in shown, "the preview says what the checkpoint leaves out and how much it takes")
    print("     " + "\n     ".join(lab.user(f"scud update --env {subject.name} --dry-run").stdout.splitlines()[-6:]))
    expect(subject.checkpoints() == [], "and takes none")
    started = time.monotonic()
    receipt = subject.change("update")
    print(f"     preview and update took {time.monotonic() - started:.0f} seconds")
    [checkpoint] = subject.checkpoints()
    expect(receipt["recovery"]["id"] == checkpoint["id"], "the receipt names the checkpoint")
    expect(subject.native() != before, f"{len(receipt['plan']['actions'])} packages were updated")
    stored(subject, checkpoint, before)
    storage = [one for one in lab.scud("list")["payload"]["storage"] if one["kind"] == "checkpoint"]
    expect([one["name"] for one in storage if one["owner"] == subject.environment["environmentId"]]
           == [checkpoint["image"]], "the storage list has it")

    old, operation = subject.root, receipt["operationId"]
    subject.inside("echo newer > /home/newer; echo newer > /opt/newer")
    preview = subject.rollback(operation)["payload"]
    print("     " + "\n     ".join(lab.user(f"scud rollback {operation}").stdout.splitlines()[-8:]))
    expect(len(preview["packages"]) == len(receipt["outcome"]["changes"])
           and [one["operationId"] for one in preview["lost"]] == [operation]
           and preview["keptRoot"] == old, "the preview names the packages, the lost operation and the old root")
    expect(lab.environment(subject.name)["current"] == 1, "and changes nothing")
    subject.back(operation)
    subject.is_as_before(before, "after the update and the way back")
    expect(subject.environment["current"] == 2 and subject.root != old, "in a new generation")
    expect(subject.inside("cat /home/marker /home/newer") == "home\nnewer", "/home has also what is newer")
    expect(lab.text(f"scud exec {subject.name} -- cat {project}/marker; cat {subject.shared}/marker") == "outside\noutside",
           "and the shared directory is the same one")
    expect(subject.inside("test -e /opt/newer || echo absent") == "absent"
           and lab.text(f"podman start {old} > /dev/null; podman exec {old} cat /opt/newer; "
                        f"podman stop --time 0 {old} > /dev/null") == "newer",
           "a newer file elsewhere is only in the old root, which stays")
    expect(lab.host() == host, "the host's packages, repositories and keyrings are unchanged")
    # The next update stores this root on top of the checkpoint that it was made from.
    again = lab.scud(f"checkpoint {subject.name}")
    if again["status"] != "success":
        print(json.dumps(again["diagnostics"], indent=2))
    expect(again["status"] == "success", "a restored root can be stored too")
    again = again["payload"]["checkpoint"]
    expect(lab.scud(f"checkpoint {subject.name} --remove {again}")["status"] == "success", "and that one be removed")
    return operation


def untouched(subject, before, codes):
    expect(codes == ["checkpoint-failed"], f"the update is refused: {codes}")
    expect(subject.native() == before and subject.state() == "ready", "no package changed, and it is ready")


def refusals(subject):
    heading(f"{subject.name}: no update without a checkpoint")
    lab, before = subject.lab, subject.native()
    kept = subject.checkpoints()
    lab.user(f"scud exec {subject.name} -- sleep 1234 > /dev/null 2>&1 &")
    lab.text(f"until podman top {subject.root} comm 2> /dev/null | grep -q sleep; do sleep 0.2; done; sleep 1")
    plan = subject.scud("update --dry-run")["payload"]
    expect("sleep" in " ".join(plan["recovery"]["problems"]), "the preview says which program is in the way")
    refused = subject.scud(f"update --plan {plan['plan']['id']}")
    print("     " + refused["diagnostics"][0]["message"])
    lab.text("pkill -u $(id -u) -f 'sleep 123[4]'; sleep 1")
    untouched(subject, before, refused["codes"])

    # Too little room is known before anything is stored.
    lab.text("free=$(df --output=avail -B1 ~ | tail -1); fallocate -l $((free - (512 << 20))) ~/filler; df -h ~")
    refused = subject.scud(f"update --plan {subject.plan('update')['id']}")
    lab.text("rm ~/filler")
    print("     " + refused["diagnostics"][0]["message"])
    untouched(subject, before, refused["codes"])
    # A disk that is full in the middle of it. Podman writes the layer to this directory first.
    subject.inside("head -c 300M /dev/urandom > /root/large")
    lab.operator("sudo mount -t tmpfs -o size=64m,mode=1777 tmpfs /var/tmp")
    refused = subject.scud(f"update --plan {subject.plan('update')['id']}")
    lab.operator("sudo umount /var/tmp")
    print("     " + refused["diagnostics"][0]["message"])
    untouched(subject, before, refused["codes"])
    expect(subject.checkpoints() == kept and len(lab.text(IMAGES).split()) == len(kept),
           "nothing is left of either in the record or in Podman")


def killed(subject):
    heading(f"{subject.name}: Scud is killed while a checkpoint is made")
    lab, before = subject.lab, subject.native()
    kept, images = subject.checkpoints(), set(lab.text(IMAGES).split())
    plan = subject.plan("update")
    lab.user(f"scud update --env {subject.name} --plan {plan['id']} > /dev/null 2>&1 & scud=$!; "
             "until pgrep -u $(id -u) -f 'podman commi[t]' > /dev/null || ! kill -0 $scud; do :; done; kill -KILL $scud")
    left = [one for one in subject.checkpoints() if one not in kept]
    expect(len(left) == 1 and left[0]["stored"] is None, "the record has an unfinished checkpoint")
    expect(subject.rollback(left[0]["id"])["codes"] == ["checkpoint-unfinished"], "which nobody can go back to")
    expect(subject.state() == "ready" and [one["generation"] for one in subject.checkpoints()][-1]
           == subject.environment["current"], "the environment is ready")
    settled = subject.scud_reconcile()
    expect(settled["status"] == "unchanged" and subject.checkpoints() == kept, "the next command removes it")
    lab.text("while pgrep -u $(id -u) -f 'podman commi[t]' > /dev/null; do sleep 0.2; done")
    expect(set(lab.text(IMAGES).split()) == images, "Podman has nothing of it, although it went on after the kill")
    expect(subject.native() == before, "and no package changed")


def broken(subject):
    heading(f"{subject.name}: back from a change that was cut off")
    lab, before = subject.lab, subject.native()
    subject.inside("rm -f /root/large")
    running = f"podman top {subject.root} args 2> /dev/null | grep -q 'dpkg .*--status-fd'"
    for pause in (1, 3, 6):
        plan = subject.plan("update")
        lab.user(f"scud update --env {subject.name} --plan {plan['id']} > /dev/null 2>&1 & scud=$!; until {running} || "
                 f"! kill -0 $scud; do :; done; sleep {pause}; kill -KILL $scud; podman kill {subject.root}")
        [operation] = subject.scud_reconcile()["payload"]["operations"]
        print(f"     {len(plan['actions'])} packages, after {pause} seconds: {operation['outcome']['state']}")
        if operation["outcome"]["state"] == "needs-repair":
            break
    print("     " + "\n     ".join(operation["outcome"]["problems"][:3]))
    expect(subject.state() == "needs-repair", "the root is not whole, and the environment says so")
    subject.back(operation["operationId"])
    subject.is_as_before(before, "after the way back from it")
    expect(subject.inside("cat /home/newer") == "newer", "/home is what it was")

    heading(f"{subject.name}: back after Podman has lost the root, and after a kill on the way")
    lab.text(f"podman rm --force {subject.root}")
    current = subject.environment["current"]
    containers = f"podman ps --all --quiet --filter label={LABEL}"
    shown = subject.rollback(operation["operationId"])["payload"]
    expect(shown["packages"] is None, "the preview says that nobody can read the packages of now")
    count = len(lab.text(containers).split())
    lab.user(f"scud rollback {operation['operationId']} --yes > /dev/null 2>&1 & scud=$!; "
             f"until test $({containers} | wc -l) -gt {count} || ! kill -0 $scud; do :; done; kill -KILL $scud")
    now = lab.environment(subject.name)
    unfinished = now["generations"][-1]
    expect(now["current"] == current and unfinished["state"] == "provisioning",
           "a rollback that is killed does not become the current generation")
    subject.back(operation["operationId"])
    subject.is_as_before(before, "after the second try")
    states = [one["state"] for one in subject.environment["generations"]]
    expect(states[-2:] == ["failed", "ready"] and unfinished["root"] not in lab.held(),
           f"and what was left of the first one is gone: {states}")
    expect(subject.inside("cat /home/newer") == "newer", "/home is still what it was")


def lost(subject):
    heading(f"{subject.name}: checkpoints of its user, exports, and what is refused")
    lab = subject.lab
    done = lab.scud(f"checkpoint {subject.name}")
    expect(done["status"] == "success" and done["payload"]["excluded"][0] == "/home", "`scud env checkpoint` takes one")
    own = done["payload"]["checkpoint"]
    installed = subject.change("install jq")
    expect(installed["recovery"] == {"kind": "none", "reason": "only-before-updates"},
           "an installation takes none and says so")
    expect(subject.rollback(installed["operationId"])["codes"] == ["no-checkpoint"], "so there is no way back to before it")
    exported = json.loads(lab.user(f"scud export jq --env {subject.name} --as jq-here --json").stdout)
    expect(exported["payload"] is not None, "its command is exported")
    subject.back(own)
    expect("jq" not in subject.installed(), "the checkpoint of the user has no jq")
    [export] = json.loads(lab.user("scud exports jq-here --json").stdout)["payload"]["exports"]
    print(f"     {export['findings']}")
    expect(export["findings"] and lab.user("scud launch jq-here -- --version").returncode == 125,
           "`scud exports` says that there is another root now, and nothing is started in place of the program")
    lab.text("scud unexport jq-here")

    second = lab.scud(f"checkpoint {subject.name}")["payload"]["checkpoint"]
    generations = len(lab.environment(subject.name)["generations"])
    lab.text(f"podman image rm localhost/scud-checkpoint:{second}")
    expect(subject.rollback(f"{second} --yes")["codes"] == ["checkpoint-missing"]
           and len(lab.environment(subject.name)["generations"]) == generations,
           "one that Podman no longer has is refused before anything is built")
    expect(lab.scud(f"checkpoint {subject.name} --remove {second}")["status"] == "success", "and can be forgotten")
    expect(lab.scud(f"checkpoint {subject.name} --remove {own}")["codes"] == ["checkpoint-in-use"],
           "one that a root was made from stays")
    # Podman fills an empty volume from the image when a container is made.
    subject.inside("find /home -mindepth 1 -delete")
    subject.back(own)
    expect(subject.inside("ls -A /home") == "", "a /home that somebody has emptied stays empty")
    subject.inside("echo home > /home/marker")
    without = subject.scud(f"update --no-checkpoint --plan {subject.plan('update')['id']}")
    expect(without["payload"]["receipt"]["recovery"] == {"kind": "none", "reason": "declined"},
           "`--no-checkpoint` updates and records that there is no way back")


def native(lab):
    heading("The host has no checkpoint")
    records = f"{IMAGES}; sha256sum ~/.local/share/scud/environments/registry.json"
    before = lab.text(records)
    shown = json.loads(lab.user("scud install tree --dry-run --json").stdout)["payload"]
    expect(shown["recovery"] == {"kind": "none", "reason": "native-host"}, "the preview says so")
    done = json.loads(lab.operator(f"sudo scud install tree --plan {shown['plan']['id']} --json").stdout)
    if done["status"] != "success":
        print(json.dumps(done, indent=2))
    receipt = done["payload"]["receipt"]
    print(json.dumps({"operation": receipt["operationId"], "recovery": receipt["recovery"]}))
    expect(receipt["recovery"] == shown["recovery"], "and the receipt too")
    refused = json.loads(lab.user(f"scud rollback {receipt['operationId']} --yes --json").stdout)
    print("     " + refused["diagnostics"][0]["message"])
    expect(refused["diagnostics"][0]["code"] == "rollback-of-host", "a rollback is refused with that reason")
    expect(lab.text(records) == before, "nothing was stored")


def retire(subject):
    removed = subject.lab.scud(f"remove {subject.name} --yes")
    if removed["status"] != "success":
        print(json.dumps(removed["diagnostics"], indent=2))
    expect(removed["status"] == "success" and removed["payload"]["removed"]["checkpoints"],
           f"{subject.name} is removed with its checkpoints")
    expect(subject.lab.text(IMAGES) == "", "Podman has no checkpoint any more")
    [volume] = subject.environment["dataVolumes"]
    kept = subject.lab.text(f"podman unshare cat $(podman volume inspect --format '{{{{.Mountpoint}}}}' {volume})/marker")
    expect(kept == "home", "and /home is still there")
    subject.lab.text(f"podman volume rm {volume}")


def check_recovery(lab, others=(DEBIAN, KALI, FEDORA)):
    started = time.monotonic()
    ubuntu = Subject(lab, UBUNTU)
    there_and_back(ubuntu)
    for step in (refusals, killed, broken, lost, retire):
        step(ubuntu)
    # Each of them counts only for itself.
    for distribution in others:
        subject = Subject(lab, distribution)
        there_and_back(subject)
        retire(subject)
    print(f"{time.monotonic() - started:.0f} seconds")


def check_runc(lab, *, approved_disposable=False):
    """Exercise the default runtime only on an explicitly approved runc-only disposable host.

    This is a log observation for this case, not a receipt for the whole recovery suite.
    Never change a host runtime, its binaries or Podman's neutral configuration to get a pass.
    """
    doctor_status = None

    def outcome(verdict, reason):
        result = {"criterion": "default-runc-recovery", "verdict": verdict, "reason": reason,
                  "doctorExitStatus": doctor_status}
        print(json.dumps(result), flush=True)
        return result

    if not approved_disposable:
        return outcome("Not run", "requires an explicitly approved, already provisioned runc-only disposable host")
    try:
        # Lab.scud intentionally reads structured rejections even when a command
        # exits nonzero. That is not sufficient proof for starting this case.
        completed = lab.user("scud env doctor --json")
        if type(completed.returncode) is int:
            doctor_status = completed.returncode
        if doctor_status != 0:
            return outcome("Not run", "doctor did not exit successfully")
        doctor = json.loads(completed.stdout)
        diagnostics = doctor["diagnostics"]
        runtime = doctor["payload"]["runtime"]
        backend = runtime["backend"]
        version = runtime["version"]
        selected = runtime["ociRuntime"]
        problems = runtime["problems"]
        cycle = runtime["cycle"]
    except (Failed, OSError, AttributeError, KeyError, TypeError, ValueError):
        return outcome("Not run", "doctor did not provide a readable runtime observation")
    if (doctor.get("status") != "success" or diagnostics != [] or backend != "podman" or
            problems != [] or cycle is not None or
            not isinstance(version, str) or re.fullmatch(r"(?:4\.9|6\.2)\.[0-9]+", version) is None or
            not isinstance(selected, str) or re.fullmatch(r"runc [^\s]+", selected) is None):
        return outcome("Not run", "doctor did not observe a naturally selected qualified runc on a ready host")
    heading(f"The same with {selected}")
    subject = Subject(lab, UBUNTU)
    there_and_back(subject)
    lost(subject)
    retire(subject)
    return outcome("Pass", "the default runc recovery sequence completed")


def before_power_cut(lab):
    """Leaves a root in the middle of an update."""
    heading("The power fails while the packages of a root change")
    subject = Subject(lab, UBUNTU)
    before = subject.native()
    plan = subject.plan("update")
    print(f"     an update of {len(plan['actions'])} packages")
    lab.user(f"nohup scud update --env {subject.name} --plan {plan['id']} > /dev/null 2>&1 & "
             f"until podman top {subject.root} args 2> /dev/null | grep -q 'dpkg .*--status-fd'; do :; done; sleep 2")
    return subject, before


def after_power_cut(subject, before):
    lab = subject.lab
    settled = subject.scud_reconcile()
    [operation] = settled["payload"]["operations"]
    print(f"     {operation['outcome']['state']}: {operation['outcome']['problems'][:2]}")
    expect(operation["recovery"]["kind"] == "checkpoint" and lab.text(IMAGES) != "",
           "the receipt and the checkpoint survived")
    subject.back(operation["operationId"])
    subject.is_as_before(before, "after a power cut and the way back")
    expect(subject.inside("cat /home/marker /opt/marker") == "home\nopt", "with the files of before")

    heading("The power fails while a checkpoint is made")
    kept = subject.checkpoints()
    subject.inside("head -c 300M /dev/urandom > /root/large; sync")
    lab.user(f"nohup scud env checkpoint {subject.name} > /dev/null 2>&1 & "
             "until pgrep -u $(id -u) -f 'podman commi[t]' > /dev/null; do :; done")
    return kept


def after_second_cut(subject, kept):
    lab = subject.lab
    left = [one for one in subject.checkpoints() if one not in kept]
    print(f"     left: {[(one['id'], one['stored']) for one in left]}")
    expect(all(one["stored"] is None for one in left), "no unfinished checkpoint is called finished")
    subject.scud_reconcile()
    expect(subject.checkpoints() == kept, "the next command removes it")
    expect(subject.state() == "ready" and subject.inside("cat /home/marker /opt/marker") == "home\nopt",
           "the environment is ready and has its files")
    retire(subject)
