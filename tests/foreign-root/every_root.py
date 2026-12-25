"""Every root of a user, and the host if it has pacman: one command, one outcome each, and what `scud doctor` and
`scud inspect` say about them."""
import json
import re
import shlex
import time

from lifecycle import Failed, expect, heading
from packages import Packages

# Whatever is about the person has this in it, and no report may show it.
MARKER = "marker0042"
# Scud keeps the lines that APT and dpkg mark as warnings or errors, whoever printed them.
SCRIPT_SAYS = "a script may print anything"
UBUNTU = ("ubuntu", "24.04")
FEDORA = ("fedora", "45")


class Root(Packages):
    """An environment with one package that is older than it could be."""

    def __init__(self, lab, name, system, options=""):
        self.lab, self.name, self.system = lab, name, system
        created = lab.scud(f"create {name} --distro {system[0]} --release {system[1]} {options}")
        if created["status"] != "success":
            print(json.dumps(created, indent=2))
        expect(created["status"] == "success", f"an environment {name} with {system[0]} {system[1]}")
        self.environment = lab.environment(name)
        self.id = self.environment["environmentId"]
        self.root = self.environment["generations"][0]["root"]
        fetched = self.scud("sources refresh")
        expect(fetched["status"] == "success", "it has package lists")
        self.published = {index["repository"]: index["publishedAt"] for index in fetched["payload"]["indexes"]}
        self.package = "vim-minimal" if system == FEDORA else "libjq1"
        self.age()

    def age(self):
        """Has the package manager install an older version that its own repositories still have."""
        if self.system == FEDORA:
            offered = self.inside(f"dnf5 --quiet --cacheonly repoquery --queryformat '%{{evr}}\\n' {self.package}")
            installed = self.inside(f"rpm -q --queryformat '%{{EPOCH}}:%{{VERSION}}-%{{RELEASE}}' {self.package}")
            self.old = min(offered.splitlines(), key=lambda version: [int(part) for part in re.findall("[0-9]+", version)])
        else:
            installed = None
            self.old = self.inside(f"apt-cache madison {self.package} | grep ' noble/' | cut -d '|' -f 2")
        if installed != self.old:
            self.change(f"install '{self.package}={self.old}'")
        expect(self.version() == self.old, f"{self.name} has the older {self.package} {self.old}")

    def native(self):
        """The installed packages as the root's own package manager lists them."""
        if self.system == FEDORA:
            text = self.inside("rpm -qa --queryformat '%{NAME} %|EPOCH?{%{EPOCH}:}|%{VERSION}-%{RELEASE}\\n' "
                               "| grep -v ^gpg-pubkey | LC_ALL=C sort")
        else:
            text = self.inside("dpkg-query -W -f '${Package} ${Version} ${db:Status-Status}\\n' | LC_ALL=C sort")
        return text

    def version(self):
        [version] = [line.split()[1] for line in self.native().splitlines() if line.split()[0] == self.package]
        return version


def update(lab, options="", run=None):
    done = (run or lab.user)(f"scud update --all {options} --json")
    if not done.stdout:
        raise Failed(f"scud update --all printed nothing: {done.stderr}")
    result = json.loads(done.stdout)
    result["exit"], result["progress"] = done.returncode, done.stderr
    print(f"     exit {done.returncode}, {result['status']}")
    for entry in result["payload"]["roots"]:
        target, codes = entry["target"], [one["code"] for one in entry["diagnostics"]]
        print(f"     {target['environmentId']} {target['name']}: {entry['status']} {codes}")
    return result


def ends(result):
    """The status and the first code of each root, by its name."""
    return {entry["target"]["name"]: (entry["status"], next((one["code"] for one in entry["diagnostics"]), None))
            for entry in result["payload"]["roots"]}


def entry(result, name):
    return next(one for one in result["payload"]["roots"] if one["target"]["name"] == name)


def plans(lab, *names):
    """The plans of these roots from a preview of all of them, as options."""
    preview = update(lab, "--dry-run")
    ids = {one["target"]["name"]: (one["payload"] or {}).get("plan", {}).get("id") for one in preview["payload"]["roots"]}
    return " ".join(f"--plan {ids[name]}" for name in names if ids[name])


def check_ends(lab, project):
    heading("One root that is updated, one that fails and one that cannot be started")
    # The name of the user, the place of the project and the names of the environments all have the marker.
    lab.text(f"mkdir -p {project}")
    fine = Root(lab, "fine", FEDORA)
    broken = Root(lab, f"broken-{MARKER}", UBUNTU)
    lost = Root(lab, "lost", UBUNTU, f"--share project={project} --yes")
    roots = {root.name: root for root in (fine, broken, lost)}
    preview = update(lab, "--dry-run")
    expect((preview["status"], preview["exit"]) == ("success", 0), "each of them has a plan")
    order = [one["target"]["environmentId"] for one in preview["payload"]["roots"]]
    expect(order == sorted(order) and set(order) == {root.id for root in roots.values()},
           "they are in the order of their IDs, and there is no other root")
    for name, root in roots.items():
        dates = {one["repository"]: one["publishedAt"] for one in entry(preview, name)["payload"]["plan"]["indexes"]}
        expect(dates == root.published, f"the lists of {name} have their dates: {dates}")
    options = plans(lab, *roots)
    before = {name: root.native() for name, root in roots.items()}
    # The update may bring another ldconfig, which then goes beside this one.
    broken.inside("dpkg-divert --local --rename --divert /usr/sbin/ldconfig.real --add /usr/sbin/ldconfig > /dev/null "
                  "&& printf '%s\\n' '#!/bin/sh' "
                  f"'echo \"W: {SCRIPT_SAYS}, also /home/{MARKER}/x and https://{MARKER}@mirror.invalid/{MARKER}\" >&2' "
                  "'exit 1' > /usr/sbin/ldconfig && chmod 755 /usr/sbin/ldconfig")
    lab.text(f"mv {project} {project}.away")
    result = update(lab, f"{options} --request {MARKER}")
    lab.text(f"mv {project}.away {project}")
    print(json.dumps(result["diagnostics"], indent=2))
    found = ends(result)
    expect(found["fine"] == ("success", None) and found[broken.name] == ("partial", "needs-repair")
           and found["lost"][0] == "failed", f"three entries have three different ends: {found}")
    expect((result["status"], result["exit"]) == ("partial", 6), "and the whole is only partial")
    after = {name: root.native() for name, root in roots.items()}
    expect(after["lost"] == before["lost"], "the one that could not be started is what it was")
    for root in (fine, broken):
        changes = entry(result, root.name)["payload"]["receipt"]["outcome"]["changes"]
        listed = {line.split()[0]: line.split()[1] for line in after[root.name].splitlines()}
        told = {one["after"]["name"]: one["after"]["versionRaw"] for one in changes}
        differs = {line.split()[0] for line in set(after[root.name].splitlines()) - set(before[root.name].splitlines())}
        expect(all(listed[name] == version.removeprefix("0:") for name, version in told.items()) and differs <= set(told),
               f"the package manager of {root.name} lists exactly the {len(told)} changes of its entry")
    expect(fine.version() != fine.old, f"{fine.package} is {fine.version()} now")
    expect(lab.text("podman ps --quiet") == "", "no root was left running")
    return fine, broken, lost, entry(result, broken.name)["payload"]["receipt"]


def snapshot(lab):
    """What a look must not change."""
    return lab.text("podman ps --all --format '{{.Names}} {{.State}} {{.StartedAt}}' | LC_ALL=C sort; "
                    "find ~/.local/share/scud ~/.local/state/scud -type f -exec sha256sum {} + 2> /dev/null | LC_ALL=C sort")


def doctor(lab, run=None):
    before = snapshot(lab)
    done = (run or lab.user)("scud doctor --json")
    result = json.loads(done.stdout)
    after = snapshot(lab)
    if after != before:
        print("\n".join(sorted(set(before.splitlines()) ^ set(after.splitlines()))))
    expect(after == before, "`scud doctor` changed no record and started no root")
    findings = result["payload"]["findings"]
    for finding in findings:
        print(f"     {finding['code']} in {finding['environmentId']}: {finding['message']}\n       next: {finding['next']}")
    complete = all(finding["examined"] for finding in findings)
    expect(done.returncode == (0 if complete else 7), f"it looked at {'everything' if complete else 'less than everything'}")
    return {(finding["code"], finding["environmentId"]): finding["next"] for finding in findings}


def check_diagnosis(lab, fine, broken, lost):
    heading("What needs attention, and the command that leads on")
    expect(doctor(lab) == {("needs-repair", broken.id): f"scud env rebuild {broken.id}"},
           "the root whose update failed is the only finding")
    lab.text(f"podman rm {lost.root}")
    findings = doctor(lab)
    expect(set(findings) == {("needs-repair", broken.id), ("root-missing", lost.id)}, "so is one that Podman has lost")

    # Records on a disk without room. There is no environment there, so this is all that can be found.
    small = "/tmp/scud-small"
    made = lab.operator(f"sudo mkdir -p {small} && sudo mount -t tmpfs -o size=1m,mode=777 tmpfs {small}")
    expect(made.returncode == 0, "a file system of one megabyte")
    full = lab.user(f"XDG_DATA_HOME={small} scud doctor --json")
    found = [one["code"] for one in json.loads(full.stdout)["payload"]["findings"]]
    expect(found == ["room-low"], f"a disk without room for Scud's records is found: {found}")
    lab.operator(f"sudo umount {small}")

    # The file of one operation is damaged, and there is no runtime.
    file = lab.text("ls ~/.local/share/scud/operations/*.json | head -1")
    lab.text(f"cp -p {file} /tmp/kept-{MARKER} && echo '{{' > {file}")
    lab.operator("sudo mv /usr/bin/podman /usr/bin/podman.away")
    done = lab.user("scud doctor --json")
    lab.operator("sudo mv /usr/bin/podman.away /usr/bin/podman")
    result = json.loads(done.stdout)
    unseen = sorted(one["code"] for one in result["payload"]["findings"] if not one["examined"])
    print(json.dumps(result["diagnostics"], indent=2))
    expect(unseen == ["record-unreadable", "runtime-not-ready"] and done.returncode == 7,
           "what could not be looked at is named, and never silence")
    lab.text(f"cp -p /tmp/kept-{MARKER} {file}")

    for (code, _), command in findings.items():
        done = lab.user(command)
        expect(done.returncode == 0, f"{code}: `{command}` works")
    expect(doctor(lab) == {}, "and then nothing needs attention")
    text = lab.text("scud doctor")
    print(text)
    expect(text.startswith("Nothing needs attention."), "which it says")
    expect(fine.version() != fine.old, "the root that was fine is what it was")


def check_report(lab, receipt):
    heading("One operation for somebody else")
    operation = receipt["operationId"]
    history = lab.text(f"scud history {operation} --json")
    expect(MARKER in history and SCRIPT_SAYS in history, "the complete record has names, paths and what scripts printed")
    for form in ("", " --json"):
        shown = lab.text(f"scud inspect {operation}{form}")
        print(shown)
        expect(MARKER not in shown and SCRIPT_SAYS not in shown, "nothing of that is in the report")
        expect(operation in shown and "libjq1" in shown and "needs-repair" in shown,
               "it still has the operation, the packages and the reason")
    messages = lab.text(f"scud inspect {operation} --messages")
    print("\n".join(line for line in messages.splitlines() if SCRIPT_SAYS in line or line.startswith("Messages")))
    expect(SCRIPT_SAYS in messages and "Scripts can print anything" in messages, "on demand it has the text, with a warning")
    expect(MARKER not in messages and "https://[...]@mirror.invalid/[...]" in messages,
           "without the names, the paths and all of the address but its host")


def background(lab, options, until, then):
    """Starts an update of everything, waits for a line of its progress and then does something to it."""
    script = f"""rm -f /tmp/all.out /tmp/all.err
        setsid scud update --all {options} --json > /tmp/all.out 2> /tmp/all.err & scud=$!
        until grep -q {shlex.quote(until)} /tmp/all.err || ! kill -0 $scud 2> /dev/null; do sleep 0.02; done
        {then}
        wait $scud; echo $?; cat /tmp/all.err >&2"""
    done = lab.user(script)
    print("     " + "\n     ".join(done.stderr.splitlines()))
    return int(done.stdout.split()[-1]), lab.text("cat /tmp/all.out")


def check_hold(lab, held):
    heading("One root with a hold")
    held.inside(f"apt-mark hold {held.package}")
    plan = entry(update(lab, "--dry-run"), held.name)["payload"]
    plan = plan.get("plan") or plan["receipt"]["plan"]
    names = [action["name"] for action in plan["actions"]]
    print(f"     {len(names)} actions, {plan['remarks']}")
    expect(held.package not in names and any(held.package in text for text in plan["remarks"]),
           "its entry says which package it leaves alone")
    held.inside(f"apt-mark unhold {held.package}")


def check_interruptions(lab, *roots):
    heading("An interruption between two roots, and the same request again")
    first, second = sorted(roots, key=lambda root: root.id)
    for root in (first, second):
        root.age()
    options = plans(lab, first.name, second.name) + " --request again"
    _, printed = background(lab, options, "2 of ", "kill -KILL $scud")
    expect(printed == "", "Scud was killed after the first root and said nothing")
    expect(first.version() != first.old and second.version() == second.old, "one is updated and one is not")
    count = len(json.loads(lab.text("scud history --json"))["payload"]["operations"])
    result = update(lab, options)
    expect(ends(result) == {first.name: ("unchanged", None), second.name: ("success", None)},
           "the same request answers for the first one and carries out the other")
    operations = json.loads(lab.text("scud history --json"))["payload"]["operations"]
    expect(len(operations) == count + 1, "with one more operation")
    expect(second.version() != second.old, "both are updated now")

    # A key on the terminal interrupts the whole group of processes, while the first root changes.
    for root in (first, second):
        root.age()
    code, printed = background(lab, plans(lab, first.name, second.name), "Changing the packages",
                               "kill -INT -- -$scud")
    result = json.loads(printed)
    expect(ends(result) == {first.name: ("success", None), second.name: ("rejected", "not-started")},
           f"the change that had begun came to its end, and the next one did not begin: {ends(result)}")
    expect((result["status"], code) == ("partial", 6) and second.version() == second.old, "which is partial")

    result = update(lab, plans(lab, second.name))
    expect(result["status"] == "success", "the rest is one more command")
    result = update(lab)
    expect((result["status"], result["exit"]) == ("unchanged", 3), "and then every root says that nothing is left")


def check_every_root(lab):
    started = time.monotonic()
    fine, broken, lost, receipt = check_ends(lab, f"/home/{MARKER}/secret-{MARKER}")
    check_report(lab, receipt)
    check_diagnosis(lab, fine, broken, lost)
    for root in (broken, lost):
        lab.scud(f"remove {root.name} --yes")
    other = Root(lab, "other", UBUNTU)
    check_hold(lab, other)
    check_interruptions(lab, fine, other)
    print(f"{time.monotonic() - started:.0f} seconds")


def pacman(lab):
    """Everything of the host that an update without root must leave alone."""
    return lab.operator("{ sudo find /var/lib/pacman/local /var/lib/pacman/sync /var/lib/scud -type f -exec sha256sum {} +; "
                        "ls /var/lib/pacman/db.lck; pacman -Q; } 2>&1 | LC_ALL=C sort | sha256sum").stdout


def age_host(lab):
    """The host's own record calls jq older than it is, so that the pinned repository has an update for it."""
    done = lab.operator("""set -e
        sudo pacman -S --noconfirm --needed jq > /dev/null 2>&1
        sudo scud sources refresh > /dev/null
        cd /var/lib/pacman/local
        old=$(echo jq-[0-9]*)
        sudo sed -i '/^%VERSION%$/{n;s/.*/1.0-1/}' $old/desc
        sudo mv $old jq-1.0-1
        pacman -Q jq""")
    expect(done.stdout.strip() == "jq 1.0-1", f"pacman calls its jq old: {done.stdout.strip()} {done.stderr.strip()}")


def check_with_host(lab):
    """The host of a virtual machine beside a root of Ubuntu and one of Fedora."""
    started = time.monotonic()
    heading("The host and two roots")
    ubuntu, fedora = Root(lab, "ubuntu", UBUNTU), Root(lab, "fedora", FEDORA)
    age_host(lab)
    host = "Native packages"
    before = pacman(lab)
    options = plans(lab, "ubuntu", "fedora", host)
    result = update(lab, options)
    expect(ends(result) == {"ubuntu": ("success", None), "fedora": ("success", None),
                            host: ("unauthorized", "permission-denied")}, "a user gets the environments updated")
    own = entry(result, host)["payload"]["plan"]
    print(json.dumps({"actions": own["actions"], "indexes": own["indexes"]}, indent=2))
    expect([action["name"] for action in own["actions"]] == ["jq"] and own["requiresRoot"]
           and all(index["publishedAt"] for index in own["indexes"]) and result["payload"]["roots"][-1] == entry(result, host),
           "the last entry is the host's, with its plan, the dates of its lists and that it needs root")
    expect((result["status"], result["exit"]) == ("partial", 6), "so the whole is partial")
    expect(pacman(lab) == before, "pacman's packages, lists and lock are unchanged")
    expect(ubuntu.version() != ubuntu.old and fedora.version() != fedora.old, "the two roots have the newer packages")

    root = update(lab, f"--plan {own['id']}", run=lambda script: lab.operator(f"sudo {script}"))
    expect(ends(root) == {host: ("success", None)} and root["payload"]["ownerUid"] == 0,
           "root updates the host, and the result does not speak of anybody's environments")
    expect(lab.operator("pacman -Q jq").stdout.strip() != "jq 1.0-1", "pacman has the newer jq")
    result = update(lab)
    expect((result["status"], result["exit"]) == ("unchanged", 3) and len(ends(result)) == 3,
           "and then all three say that nothing is left")

    heading("What needs attention on the host")
    expect(doctor(lab) == {}, "nothing does")
    lock = "/var/lib/pacman/db.lck"
    # pacman waits for an answer and has its lock.
    lab.operator("mkfifo /tmp/answer; sudo pacman -R jq < /tmp/answer > /dev/null 2>&1 & "
                 f"exec 3> /tmp/answer; until test -e {lock}; do sleep 0.1; done; sleep 600 >&3 2> /dev/null &")
    held = doctor(lab)
    [(code, place)] = held
    expect((code, place) == ("native-lock-held", "native"), "a lock with a process of pacman")
    shown = lab.operator(held[code, place])
    print(shown.stdout)
    expect("pacman -R jq" in shown.stdout, f"`{held[code, place]}` shows it")
    lab.operator(f"sudo pkill -x pacman; while pgrep -x pacman; do sleep 0.1; done; sudo rm -f {lock}; sudo touch {lock}")
    left = doctor(lab)
    expect(set(left) == {("native-lock-left", "native")}, "a lock without one")
    nobody = lab.operator(left["native-lock-left", "native"])
    expect(nobody.returncode == 1, f"`{left['native-lock-left', 'native']}` finds that nobody has it")
    expect(lab.operator(f"test -e {lock}").returncode == 0, "it is still there: only a person deletes it")
    # The host cannot say now whether it is up to date, so nobody may claim it.
    busy = update(lab, "--wait 0")
    expect(ends(busy)[host] == ("failed", "backend-busy") and busy["status"] == "failed",
           "a host that does not answer is neither up to date nor a success")
    lab.operator(f"sudo rm {lock}")

    heading("Scud is killed in the middle of a change")
    ubuntu.age()
    options = plans(lab, "ubuntu")
    running = f"podman top {ubuntu.root} args 2> /dev/null | grep -q 'dpkg .*--status-fd'"
    lab.user(f"scud update --all {options} > /dev/null 2>&1 & scud=$!; until {running} || ! kill -0 $scud; do :; done; "
             f"kill -KILL $scud; podman kill {ubuntu.root}; "
             f"until podman inspect --format '{{{{.State.Status}}}}' {ubuntu.root} | grep -qx exited; do sleep 0.1; done")
    found = doctor(lab)
    expect(found == {("operation-unresolved", ubuntu.id): "scud reconcile"}, "the operation is one finding")
    operation = json.loads(lab.text("scud history --json"))["payload"]["operations"][-1]["operationId"]
    report = lab.text(f"scud inspect {operation}")
    print(report)
    expect("outcome: not known" in report and "operation-unresolved" in report, "and the report says that nobody knows")
    other = update(lab)
    expect(ends(other)["fedora"] == ("unchanged", None) and other["status"] != "unchanged",
           "the other roots still answer, and the whole is not up to date")
    lab.user("scud reconcile")
    found = doctor(lab)
    print(f"     after `scud reconcile`: {found}")
    expect(("operation-unresolved", ubuntu.id) not in found, "`scud reconcile` led on")
    print(f"{time.monotonic() - started:.0f} seconds")
