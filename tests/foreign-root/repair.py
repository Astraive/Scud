"""What a full disk, a lost network and a stopped root leave behind, and how `scud repair` finishes it.

Every state is read with the root's own package manager. Scud's own report has to agree with it.
"""
import json
import shlex
import time

from distributions import DEBIAN, FEDORA, KALI, UBUNTU
from lifecycle import LABEL, expect, heading
from recovery import Subject

# dpkg writes this while it works. RPM adds the new version of a package before it takes the old one away.
UNPACKED = "grep -qs '^Status: .* unpacked' /var/lib/dpkg/status /var/lib/dpkg/updates/*"
# APT finishes a package like libc6 before it goes on, so one alone can be complete a moment later.
SEVERAL = "test $(cat /var/lib/dpkg/status /var/lib/dpkg/updates/* 2> /dev/null | grep -c '^Status: .* unpacked') -gt 9"
TWICE = "rpm -qa --queryformat '%{NAME}\\n' | grep -v gpg-pubkey | sort | uniq -d | grep -q ."
# How many transactions have no end. DNF writes down that one begins before RPM starts.
BEGUN = "dnf5 --quiet history list --json 2> /dev/null | grep -o Started | wc -l"
# One more than there were. One that was cut off never gets an end.
BEGINS = f"test $({BEGUN}) -gt $(cat /root/begun)"
INCOMPLETE = "dpkg-query -W -f '${Package} ${db:Status-Status}\\n' | grep -v ' installed$\\| config-files$' | cut -d ' ' -f 1"
# Every state that dpkg leaves behind, with a package of `build-essential` for each, and how a repair ends it. While dpkg
# replaces files, and in the script before that, the package has the flag `reinstreq`, and dpkg configures no such package.
STATES = {"make": ("install reinstreq unpacked", "reinstall"),
          "patch": ("install reinstreq half-configured", "reinstall"),
          "bzip2": ("install reinstreq half-installed", "reinstall"),
          "xz-utils": ("install reinstreq installed", "reinstall"),
          "dpkg-dev": ("install ok unpacked", "configure"),
          "build-essential": ("install ok half-configured", "configure"),
          "lto-disabled-list": ("install ok half-installed", "reinstall"),
          "g++": ("deinstall ok half-installed", "reinstall"),
          "gcc": ("deinstall ok half-configured", "configure")}
# Only a file with other contents counts, and not one for configuration. The images leave out documentation.
CHANGED = {"apt": "dpkg --verify {} | grep '^..5...... ' | grep -v '^..5...... c '; true",
           "dnf": "rpm --verify --nodeps {} | grep '^..5...... ' | grep -v '^..5......  *c '; true"}
WHOLE = {"apt": "dpkg --audit; apt-get check > /dev/null && echo checked", "dnf": "dnf5 --quiet check && echo checked"}


class Broken(Subject):
    """An environment whose changes are cut off."""

    def __init__(self, lab, distribution):
        super().__init__(lab, distribution)
        self.tool = "dnf" if distribution is FEDORA else "apt"

    def native(self):
        """Every package by its name, and in Ubuntu also which of them somebody asked for. APT writes that down only at its
        end."""
        if self.tool == "dnf":
            return self.inside("rpm -qa --queryformat '%{NAME} %{EVR} %{ARCH}\\n' | grep -v ^gpg-pubkey | LC_ALL=C sort")
        return super().native() + "\n" + self.inside("apt-mark showmanual | sed 's/$/ manual/'")

    def holds_up(self, change, name, when="prerm"):
        """Has a script of an installed package wait, so that a change cannot end before somebody cuts it off."""
        script = f"/var/lib/dpkg/info/{name}.{when}"
        wait = "test -e /root/go || { touch /root/waits; sleep 600; }"
        self.inside(f"rm -f /root/go /root/waits; {{ echo '#!/bin/sh'; echo '{wait}'; tail -n +2 {script} 2> /dev/null; }} "
                    f"> /root/held; cat /root/held > {script}; chmod 755 {script}; rm /root/held; sync")
        print(f"     `{change}` waits in the {when} of {name}")

    def says(self, result):
        payload = result["payload"] or {}
        outcome = (payload.get("receipt") or {}).get("outcome")
        print(json.dumps({"status": result["status"], "codes": result["codes"], "message": self.told(result)[:400],
                          "state": outcome and outcome["state"]}, indent=2))

    @staticmethod
    def told(result):
        return " ".join(one["message"] for one in result["diagnostics"])

    def cut_off(self, arguments, moment, end="podman kill {root}"):
        """Starts a change, and ends the root once `moment` is true in it."""
        plan = self.plan(arguments)
        looks = f"podman exec {self.root} sh -c {shlex.quote(moment)} 2> /dev/null"
        print(f"     `{arguments}` of {len(plan['actions'])} packages")
        done = self.lab.user(f"scud {arguments} --env {self.name} --plan {plan['id']} > /dev/null 2>&1 & scud=$!; "
                             f"until {looks} || ! kill -0 $scud 2> /dev/null; do :; done; kill -KILL $scud; "
                             + end.format(root=self.root))
        print("     " + " ".join(done.stderr.split()))
        return plan

    def behind(self, arguments, moment):
        """Starts a change and comes back once `moment` is true in its root, or when the change is over."""
        looks = f"podman exec {self.root} sh -c {shlex.quote(moment)} 2> /dev/null"
        self.lab.user(f"nohup scud {arguments} --env {self.name} --json > ~/behind 2> ~/behind.log & scud=$!; echo $scud > ~/behind.pid; "
                      f"until {looks} || ! kill -0 $scud 2> /dev/null; do :; done")

    def come_back(self):
        """What that change has answered in the end."""
        self.lab.text("while kill -0 $(cat ~/behind.pid) 2> /dev/null; do sleep 0.5; done")
        result = json.loads(self.lab.text("cat ~/behind"))
        return result | {"codes": [one["code"] for one in result["diagnostics"]], "progress": self.lab.text("cat ~/behind.log")}

    def settled(self):
        """The operation that `scud reconcile` has looked at. The package manager may still work."""
        for _ in range(150):
            done = self.scud_reconcile()
            if done["codes"] != ["backend-busy"]:
                break
            time.sleep(2)
        [operation] = done["payload"]["operations"]
        problems = operation["outcome"]["problems"]
        print(json.dumps({"operation": operation["operationId"], "state": operation["outcome"]["state"],
                          "changes": len(operation["outcome"]["changes"]), "problems": problems[:3] + problems[3:][-1:]},
                         indent=2))
        return operation

    def repair(self, operations):
        """Approves one repair, and has the root's own tools judge the result."""
        shown = self.scud("repair --dry-run")
        if shown["status"] != "success":
            print(json.dumps(shown, indent=2)[:6000])
        payload = shown["payload"]
        expect(payload.get("repairs", []) == operations, f"the preview names {', '.join(operations)}")
        effects = {}
        for action in payload["plan"]["actions"]:
            effects.setdefault(action["effect"], []).append(action["name"])
        print(json.dumps({effect: sorted(names)[:12] + [f"{len(names)} in all"] for effect, names in effects.items()}, indent=2))
        started = time.monotonic()
        result = self.scud(f"repair --plan {payload['plan']['id']}")
        if result["status"] != "success":
            self.says(result)
            print(result["progress"], json.dumps(result["payload"], indent=2)[-6000:])
        expect(result["status"] == "success", f"one approved repair ends as planned, after {time.monotonic() - started:.0f} seconds")
        receipt = result["payload"]["receipt"]
        expect(receipt.get("repairs", []) == operations, "and its receipt names them too")
        self.whole([action["name"] for action in receipt["plan"]["actions"] if action["afterVersionRaw"]])
        again = self.scud("repair")
        expect(again["status"] == "unchanged" and "repairs" not in again["payload"]["receipt"], "repeating it changes nothing")
        return receipt

    def nothing_left(self, operations):
        """Every package is complete, so a repair has nothing to do but to settle these operations."""
        plan = self.scud("repair --dry-run")["payload"]["receipt"]["plan"]
        expect(plan["actions"] == [], "the plan of the repair is empty")
        done = self.scud(f"repair --plan {plan['id']}")
        expect(done["status"] == "unchanged" and done["payload"]["receipt"]["repairs"] == operations
               and "repairs" not in self.scud("repair")["payload"]["receipt"],
               "a repair finds that nothing is left to finish, and settles it")

    def whole(self, names):
        expect(self.inside(WHOLE[self.tool]).splitlines() == ["checked"], "its own tools find nothing incomplete")
        if self.tool == "dnf":
            expect(self.inside(f"{TWICE} && echo twice || echo once") == "once", "no package is there twice")
            history = json.loads(self.inside("dnf5 --quiet history list --json"))
            expect(max(history, key=lambda one: one["id"])["status"] == "Ok", "DNF's last transaction has its end")
        # Without a name, dpkg looks at every package.
        changed = self.inside(CHANGED[self.tool].format(" ".join(names)))
        expect(changed == "", f"every file of {len(names) or 'all'} packages is the packaged one {changed}")
        expect(self.state() == "ready", "the environment is ready")

    def retire(self):
        self.lab.scud(f"remove {self.name} --yes")
        self.lab.text(f"podman volume rm --all --force > /dev/null; test -z \"$(podman ps -aq --filter label={LABEL})\"")


def compare(subject, operation, before, names):
    """The receipt has every difference that the package manager has."""
    now = {line for line in subject.native().splitlines()}
    differs = {line.split()[0] for line in now ^ set(before.splitlines())} | set(names)
    found = {(one["after"] or one["before"])["name"] for one in operation["outcome"]["changes"]}
    expect(found == differs, f"the receipt has the {len(differs)} differences that the root's package manager has")


def stopped(subject):
    """Ubuntu, where dpkg has a record of each step."""
    heading(f"{subject.name}: the root stops while dpkg works")
    host, before = subject.lab.host(), subject.native()
    subject.cut_off("install build-essential", SEVERAL)
    expect(subject.state() == "updating", "Scud and the root ended in the middle")
    early = subject.scud("repair --dry-run")
    expect(early["codes"] == ["operation-unresolved"], "what nobody has looked at cannot be repaired")
    operation = subject.settled()
    left = subject.inside(INCOMPLETE).splitlines()
    print(f"     dpkg has {left}")
    expect(operation["outcome"]["state"] == "needs-repair" and left, "it needs repair")
    compare(subject, operation, before, left)
    expect(subject.state() == "needs-repair" and "incomplete" in subject.blocked("install nano"), "nothing goes on top of it")
    receipt = subject.repair([operation["operationId"]])
    only_what_is_damaged(receipt, left)
    expect(not [one for one in receipt["plan"]["actions"] if one["effect"] == "remove"], "no package was removed")
    wanted = {action["name"]: action for action in operation["plan"]["actions"]}
    now = subject.installed()
    expect(all(now[name]["reason"] == wanted[name]["reason"] for name in wanted if name in now),
           "each package is there for the reason of the first plan")
    expect(subject.lab.host() == host, "the host's packages are unchanged")

    heading(f"{subject.name}: an update and its repair are stopped")
    subject.holds_up("update", "hello")
    subject.cut_off("update --no-checkpoint", "test -e /root/waits")
    first = subject.settled()
    expect(first["outcome"]["state"] == "needs-repair", "the update needs repair")
    subject.inside("touch /root/go")
    # A script that fails keeps the repair from its end.
    script = "/var/lib/dpkg/info/libc-bin.postinst"
    subject.inside("dpkg --unpack $(cd /root && apt-get download libc-bin > /dev/null 2>&1; ls /root/libc-bin*.deb) > /dev/null; "
                   f"sed -i '2i echo the test wants this to fail >\\&2; exit 1' {script}; rm /root/libc-bin*")
    failed = subject.scud(f"repair --plan {subject.plan('repair')['id']}")
    subject.says(failed)
    second = failed["payload"]["receipt"]
    expect(failed["codes"] == ["needs-repair"] and subject.state() == "needs-repair", "a repair that fails is no success")
    subject.inside(f"sed -i 2d {script}")
    subject.repair([first["operationId"], second["operationId"]])

    heading(f"{subject.name}: a removal is stopped, and a file is empty")
    subject.change("install nano")
    subject.holds_up("remove", "nano")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside("touch /root/go; : > /usr/bin/nano")
    receipt = subject.repair([operation["operationId"]])
    expect(("reinstall", "nano") in {(one["effect"], one["name"]) for one in receipt["plan"]["actions"]},
           "a repair takes nothing away: the package is installed again, with its file")
    expect(subject.inside("nano --version | head -1").strip().startswith("GNU nano"), "and it runs")

    subject.holds_up("remove", "nano", "postrm")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside("touch /root/go")
    expect(subject.inside("test -e /usr/bin/nano && echo there || echo gone") == "gone", "another one is stopped after its files")
    subject.repair([operation["operationId"]])
    expect(subject.inside("nano --version | head -1").strip().startswith("GNU nano"), "the package is whole again")

    every_state(subject)
    a_file_is_gone(subject)

    heading(f"{subject.name}: dpkg begins with a package and gives up by itself")
    before, script = subject.native(), "/var/lib/dpkg/info/nano.prerm"
    subject.inside(f"test ! -e {script} || cp -p {script} /root/kept; "
                   f"printf '#!/bin/sh\\ntouch /root/half\\nexit 1\\n' > {script}; chmod 755 {script}")
    failed = subject.scud(f"remove nano --plan {subject.plan('remove nano')['id']}")
    subject.says(failed)
    receipt = failed["payload"]["receipt"]
    expect(subject.native() == before and subject.inside(INCOMPLETE + "; ls /root/half") == "/root/half",
           "dpkg calls every package complete, and half of a script has run")
    expect(failed["codes"] == ["needs-repair"] and receipt["outcome"]["changes"] == [], "so Scud does not say that nothing was done")
    subject.inside(f"rm {script} /root/half; test ! -e /root/kept || mv /root/kept {script}")
    subject.nothing_left([receipt["operationId"]])

    heading(f"{subject.name}: dpkg was stopped between two packages")
    # Then every package is complete, and dpkg's last notes are not in its list. This is one of them.
    subject.inside("dpkg-query --status bash > /var/lib/dpkg/updates/0000")
    refused = subject.inside("apt-get check 2>&1 || true")
    expect("dpkg was interrupted" in refused and subject.scud_reconcile()["status"] == "unchanged", "APT refuses to work")
    shown = subject.scud("repair --dry-run")["payload"]["plan"]
    expect(shown["actions"] == [] and "its notes" in " ".join(shown["remarks"]), f"a repair says why: {shown['remarks']}")
    subject.repair([])


def every_state(subject):
    """dpkg's own list is edited, because nobody can stop it at a chosen step between two scripts."""
    heading(f"{subject.name}: dpkg was stopped while it put new files in their places")
    # The installation that was stopped above may not have come to all of them.
    if subject.scud("install build-essential --dry-run")["status"] != "unchanged":
        subject.change("install build-essential")
    packages = subject.installed()
    reasons = {name: packages[name]["reason"] for name in STATES}
    # A run has met this by chance.
    left_in(subject, {"make": reasons["make"]}, [], {})
    heading(f"{subject.name}: the same in every state of dpkg, beside a removal that was stopped")
    subject.holds_up("remove", "nano")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside("touch /root/go")
    left_in(subject, reasons, [operation["operationId"]], {"nano": "configure"})


def left_in(subject, names, operations, others):
    """`names` are the packages with the reasons that they have to keep."""
    subject.inside("; ".join(f"sed -i '/^Package: {name}$/,/^$/s/^Status: .*/Status: {STATES[name][0]}/' /var/lib/dpkg/status"
                             for name in names))
    found = subject.inside(f"dpkg-query -W -f '${{Package}} ${{Status}}\\n' {' '.join(names)}").splitlines()
    print(f"     dpkg has {found}")
    expect(sorted(found) == sorted(f"{name} {STATES[name][0]}" for name in names), "that is what the test wanted")
    expect("incomplete" in subject.blocked("update"), "nothing goes on top of it")
    plan = subject.scud("repair --dry-run")["payload"]["plan"]
    expected = {name: STATES[name][1] for name in names} | others
    expect({action["name"]: action["effect"] for action in plan["actions"]} == expected,
           "the plan unpacks what lacks files, configures the rest, and has nothing else")
    subject.repair(operations)
    packages = subject.installed()
    expect({name: packages[name]["reason"] for name in names} == names, "each has its reason of before")


def without_files(subject):
    heading(f"{subject.name}: a repair without its files")
    subject.cut_off("install cmake", SEVERAL)
    operation = subject.settled()
    # A power cut can leave this, and only the package itself can mend it.
    name = next(one["after"]["name"] for one in operation["outcome"]["changes"] if one["after"])
    subject.inside(f"for file in $(dpkg-query -L {name}); do test -f $file -a ! -L $file && break; done; echo $file; : > $file")
    subject.inside("rm -f /var/cache/apt/archives/*.deb")
    before = subject.dpkg()
    with Offline(subject):
        result = subject.scud(f"repair --plan {subject.plan('repair')['id']}")
        subject.says(result)
        expect(result["codes"] == ["backend-unavailable"] and ".deb" in subject.told(result), "the answer names the file")
        expect(subject.dpkg() == before and subject.state() == "needs-repair", "and nothing changed")
    subject.repair([operation["operationId"]])


class Offline:
    """Takes the network from the root alone. It has to run for that."""

    def __init__(self, subject):
        self.subject = subject

    def link(self, state):
        root = self.subject.root
        pid = self.subject.lab.text(f"podman inspect --format '{{{{.State.Pid}}}}' {root}")
        done = self.subject.lab.operator(f"""for link in $(sudo nsenter -t {pid} -n ip -o link | cut -d ' ' -f 2 | cut -d : -f 1 | cut -d @ -f 1); do
            test $link = lo || sudo nsenter -t {pid} -n ip link set $link {state}; done; sudo nsenter -t {pid} -n ip -br link""")
        return done.stdout + done.stderr

    def __enter__(self):
        # A program of the user keeps the root running from one command of Scud to the next.
        self.subject.lab.user(f"podman start {self.subject.root} > /dev/null; "
                              f"podman exec --detach {self.subject.root} sleep 3600")
        print("     " + "\n     ".join(self.link("down").splitlines()))
        return self

    def __exit__(self, *_):
        self.subject.lab.user(f"podman stop --time 0 {self.subject.root}")


def lists_of(subject):
    place = "/var/lib/apt/lists" if subject.tool == "apt" else "/var/cache/libdnf5"
    kept = "-name '*InRelease' -o -name '*Packages*'" if subject.tool == "apt" else "-name repomd.xml -o -name metalink.xml"
    return subject.inside(f"find {place} \\( {kept} \\) -type f -exec sha256sum {{}} + | LC_ALL=C sort -k 2")


def lost_network(subject, package):
    heading(f"{subject.name}: the network goes away")
    lists, before = lists_of(subject), subject.native()
    history = len(subject.lab.text("ls ~/.local/share/scud/operations/*.json").split())
    with Offline(subject):
        result = subject.scud("sources refresh")
    subject.says(result)
    expect(result["codes"] == ["backend-unavailable"], "while lists are fetched: it fails")
    expect(lists and lists_of(subject) == lists, f"and the {len(lists.splitlines())} lists of before are all there")
    expect(subject.state() == "ready" and subject.native() == before, "the environment is ready and unchanged")

    if subject.tool == "apt":
        # Slow enough to be cut off in the middle. It is a part of the configuration that the plan names.
        options = "/etc/apt/apt.conf.d/99-slow"
        subject.inside(f"printf 'Acquire::http::Dl-Limit \"900\";\\nAcquire::http::Timeout \"5\";\\nAcquire::Retries \"0\";\\n' > {options};"
                       "rm -f /var/cache/apt/archives/*.deb")
        plan = subject.plan(f"install {package}")
        offline = Offline(subject)
        subject.lab.user(f"podman start {subject.root} > /dev/null; podman exec --detach {subject.root} sleep 3600")
        subject.behind(f"install {package} --plan {plan['id']}",
                       "find /var/cache/apt/archives/partial -type f -size +100k | grep -q .")
        print("     " + "\n     ".join(offline.link("down").splitlines()))
        result = subject.come_back()
        subject.lab.user(f"podman stop --time 0 {subject.root}")
    else:
        # DNF gets the packages to plan with them.
        with Offline(subject):
            result = subject.scud(f"install {package} --dry-run")
    subject.says(result)
    expect(result["codes"] == ["backend-unavailable"], "while packages are downloaded: it fails")
    expect(subject.native() == before and subject.state() == "ready", "no package changed, and the environment is ready")
    kept = len(subject.lab.text("ls ~/.local/share/scud/operations/*.json").split())
    expect(kept == history, "it did not become an operation")

    if subject.tool == "apt":
        subject.inside(f"rm {options}; apt-get -qq -y --download-only install {package} > /dev/null")
    plan = subject.plan(f"install {package}")
    with Offline(subject):
        result = subject.scud(f"install {package} --plan {plan['id']}")
    if result["status"] != "success":
        subject.says(result)
        print(result["progress"])
    expect(result["status"] == "success", "after the download: an approved change ends normally")
    expect(subject.native() != before, f"{len(plan['actions'])} packages are there")


def full_disk(subject, disk, moment):
    """`disk` is the file system that has nothing but the storage of this user's Podman."""
    heading(f"{subject.name}: the disk of the root fills up while its packages change")
    host, before = subject.lab.host(), subject.native()
    plan = subject.plan("update --no-checkpoint")
    fill = (f"sudo fallocate -l $(df --output=avail -B1 {disk} | tail -1) {disk}/filler; "
            f"sudo dd if=/dev/zero of={disk}/rest bs=4k 2> /dev/null; df -h {disk} | tail -1")
    subject.behind(f"update --no-checkpoint --plan {plan['id']}", moment)
    print("     " + subject.lab.operator(fill).stdout.strip())
    result = subject.come_back()
    print("     " + "\n     ".join(result["progress"].splitlines()[-5:]))
    subject.says(result)
    expect(result["codes"][0] in ("needs-repair", "operation-unresolved") and result["status"] != "success", "that is no success")
    during = subject.scud("repair --dry-run")
    print(f"     a repair on the full disk: {during['status']} {during['codes']}")
    subject.lab.operator(f"sudo rm -f {disk}/filler {disk}/rest")
    if result["codes"][0] == "operation-unresolved":
        # Podman could not write down its own state either.
        operation = subject.settled()
        print(json.dumps(operation["completion"], indent=2)[:3000])
    else:
        operation = result["payload"]["receipt"]
        expect("No space left on device" in subject.told(result), "and its message names the cause")
    left = subject.inside(INCOMPLETE).splitlines() if subject.tool == "apt" else []
    print(f"     {len(left)} incomplete packages, {len(operation['outcome']['changes'])} changes")
    expect(operation["outcome"]["state"] == "needs-repair", "it needs repair")
    compare(subject, operation, before, left)
    subject.repair([operation["operationId"]])
    expect(subject.lab.host() == host, "the host's packages are unchanged")


def full_records(subject, package):
    """A small file system in the place of the user's records of operations."""
    heading(f"{subject.name}: the disk of Scud's records is full")
    lab, before = subject.lab, subject.native()
    user = lab.text("id -u")
    place = lab.text("cd ~/.local/share/scud/operations; pwd")
    lab.operator(f"sudo cp -a {place} {place}.kept; sudo mount -t tmpfs -o size=2m,mode=755,uid={user} tmpfs {place}; "
                 f"sudo cp -a {place}.kept/. {place}/")
    has_apt = subject.tool == "apt"
    count = ("grep -c '^Commandline' /var/log/apt/history.log" if has_apt
             else "dnf5 --quiet history list --json | grep -o command_line | wc -l")
    started = subject.inside(count)
    plan = subject.plan(f"install {package}")
    lab.user(f"head -c 10M /dev/zero > {place}/filler")
    result = subject.scud(f"install {package} --plan {plan['id']}")
    subject.says(result)
    expect(result["codes"] == ["journal-unusable"] and "No space left on device" in subject.told(result), "nothing is recorded")
    expect(subject.inside(count) == started and subject.native() == before, f"so {subject.tool} was not started, as its own log shows")
    lab.text(f"rm {place}/filler")

    if not has_apt:
        subject.inside(f"{BEGUN} > /root/begun")
        plan = subject.plan(f"install {package}")
    subject.behind(f"install {package} --plan {plan['id']}", UNPACKED if has_apt else BEGINS)
    lab.user(f"head -c 10M /dev/zero > {place}/filler")
    result = subject.come_back()
    subject.says(result)
    expect(result["codes"] == ["operation-unresolved", "journal-unusable"], "the disk fills up during the change: nobody knows yet")
    expect(subject.scud(f"install nano --plan {plan['id']}")["status"] != "success", "nothing else starts")
    lab.text(f"rm {place}/filler")
    operation = subject.settled()
    now = subject.installed()
    expect(operation["outcome"]["state"] == "succeeded"
           and all(now[action["name"]]["versionRaw"] == action["afterVersionRaw"] for action in plan["actions"])
           and (not has_apt or not subject.inside(INCOMPLETE + " || true")),
           f"with room, `scud reconcile` finds that {subject.tool} has finished it")
    lab.operator(f"sudo cp -a {place}/. {place}.kept/; sudo umount {place}; sudo cp -a {place}.kept/. {place}/; sudo rm -r {place}.kept")


def rpm(subject):
    """Fedora, where RPM says nothing about what it was working on."""
    heading(f"{subject.name}: the root stops while RPM updates")
    host, before = subject.lab.host(), subject.native()
    subject.cut_off("update --no-checkpoint", TWICE)
    operation = subject.settled()
    compare(subject, operation, before, [])
    expect(operation["outcome"]["state"] == "needs-repair" and subject.inside(f"{TWICE} && echo twice") == "twice",
           "RPM has packages in two versions, and the update needs repair")
    expect(subject.state() == "needs-repair", "so nobody can use the environment")
    receipt = subject.repair([operation["operationId"]])
    gone = [one for one in receipt["plan"]["actions"] if one["effect"] == "remove"]
    expect(all(one["cause"]["kind"] == "replaced-by" for one in gone) and gone,
           f"the plan showed the {len(gone)} older versions that had to go")
    expect(subject.scud("update --dry-run")["status"] == "unchanged", "the repair has made the rest of the update too")

    heading(f"{subject.name}: the root stops when an installation has begun")
    begins = f"test $({BEGUN}) -gt $(cat /root/begun)"
    subject.inside(f"{BEGUN} > /root/begun")
    subject.cut_off("install emacs-nw", begins)
    first = subject.settled()
    expect(first["outcome"]["state"] == "needs-repair" and subject.state() == "needs-repair", "it needs repair")
    # And the repair itself is stopped as well.
    subject.inside(f"{BEGUN} > /root/begun")
    subject.cut_off("repair", begins)
    second = subject.settled()
    expect(second["outcome"]["state"] == "needs-repair" and second["repairs"] == [first["operationId"]], "so does its repair")
    subject.repair([first["operationId"], second["operationId"]])
    expect("emacs-nw" in subject.installed(), "the package that somebody had asked for is there")

    heading(f"{subject.name}: the root stops in the last script of a removal")
    subject.change("install nano")
    # A trigger of glibc runs this after the packages are gone.
    subject.inside("""place=$(readlink -f "$(command -v ldconfig)"); echo "$place" > /root/place; mv "$place" /root/ldconfig
        printf '%s\\n' '#!/bin/sh' 'touch /root/waits; sleep 600' > "$place"; chmod 755 "$place"; rm -f /root/waits""")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside('mv /root/ldconfig "$(cat /root/place)"; rm /root/place')
    expect("nano" not in subject.installed() and operation["outcome"]["state"] == "needs-repair",
           "the package is gone, and the removal needs repair")
    expect(subject.blocked("repair") == {"incomplete"}, "nothing is left that could be installed again")
    subject.inside("dnf5 -y --quiet reinstall bash > /dev/null 2>&1")
    subject.scud_reconcile()
    expect(subject.state() == "ready", "another transaction of DNF ends, and the environment is ready")
    expect(subject.blocked("repair") == {"incomplete"}, "but that one did not run the script, so the removal stays open")
    subject.change("install nano")
    subject.repair([operation["operationId"]])
    subject.change("remove nano")
    expect("repairs" not in subject.scud("repair")["payload"]["receipt"], "after the way that the message names, nothing is open")
    beside_a_removal(subject)
    expect(subject.lab.host() == host, "the host's packages are unchanged")


def beside_a_removal(subject):
    """A removal whose script did not finish, and an installation that was cut off after it."""
    heading(f"{subject.name}: a repair beside a removal that stays open")
    subject.change("install nano")
    subject.inside("""place=$(readlink -f "$(command -v ldconfig)"); echo "$place" > /root/place; mv "$place" /root/ldconfig
        printf '%s\\n' '#!/bin/sh' 'touch /root/waits; sleep 600' > "$place"; chmod 755 "$place"; rm -f /root/waits""")
    subject.cut_off("remove nano", "test -e /root/waits")
    removal = subject.settled()["operationId"]
    subject.inside('mv /root/ldconfig "$(cat /root/place)"; rm /root/place')
    subject.inside("dnf5 -y --quiet reinstall bash > /dev/null 2>&1")
    subject.scud_reconcile()
    subject.inside(f"{BEGUN} > /root/begun")
    subject.cut_off("install cmake", f"test $({BEGUN}) -gt $(cat /root/begun)")
    installation = subject.settled()["operationId"]
    shown = subject.scud("repair --dry-run")["payload"]
    expect((shown["repairs"], shown["plan"]["leftOpen"]) == ([installation], [removal]),
           "the plan names the installation as finished and the removal as open")
    expect(any(removal in one and "nano was removed" in one for one in shown["plan"]["remarks"]), "and says why")
    done = subject.scud(f"repair --plan {shown['plan']['id']}")
    expect(done["status"] == "success" and done["payload"]["receipt"]["repairs"] == [installation], "so does the receipt")
    expect("cmake" in subject.installed() and "nano" not in subject.installed(), "one is there, and the other one stays away")
    expect(subject.blocked("repair") == {"incomplete"}, "the removal is still open")

    heading(f"{subject.name}: somebody finishes that removal with DNF alone")
    subject.inside("dnf5 -y --quiet install nano > /dev/null 2>&1 && dnf5 -y --quiet remove nano > /dev/null 2>&1")
    print("     " + subject.inside("dnf5 --quiet history info --json last"))
    subject.scud_reconcile()
    subject.nothing_left([removal])


def another(subject):
    """Debian and Kali, whose dpkg works like the one of Ubuntu and has other packages and rules."""
    heading(f"{subject.name}: the root stops while dpkg works")
    host, before = subject.lab.host(), subject.native()
    subject.cut_off("install build-essential", SEVERAL)
    operation = subject.settled()
    left = subject.inside(INCOMPLETE).splitlines()
    print(f"     dpkg has {left}")
    expect(operation["outcome"]["state"] == "needs-repair" and left, "it needs repair")
    compare(subject, operation, before, left)
    found = json.loads(subject.lab.user("scud doctor --json").stdout)["payload"]["findings"]
    own = [one["code"] for one in found if one["environmentId"] == subject.environment["environmentId"]]
    print(f"     scud doctor: {own}")
    expect("needs-repair" in own, "`scud doctor` names it")
    only_what_is_damaged(subject.repair([operation["operationId"]]), left)
    a_file_is_gone(subject)
    expect(subject.lab.host() == host, "the host's packages are unchanged")


def only_what_is_damaged(receipt, left):
    whole = [one["name"] for one in receipt["plan"]["actions"] if one["effect"] == "reinstall" and one["name"] not in left]
    expect(whole == [], f"no complete package counts as damaged, although the image leaves out documentation {whole}")


def a_file_is_gone(subject):
    heading(f"{subject.name}: a file of a complete package is gone")
    if "nano" not in subject.installed():
        subject.change("install nano")
    subject.holds_up("remove", "nano")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside("touch /root/go; rm /usr/bin/nano /etc/nanorc")
    print("     " + "; ".join(subject.inside("dpkg --verify nano || true").splitlines()))
    receipt = subject.repair([operation["operationId"]])
    expect([(one["effect"], one["name"]) for one in receipt["plan"]["actions"]] == [("reinstall", "nano")],
           "the package is installed again, and no other one")
    expect(subject.inside("nano --version | head -1").strip().startswith("GNU nano"), "the program is there again")
    expect(subject.inside("test -e /etc/nanorc && echo there || echo gone") == "gone", "a deleted configuration file stays away")

    # With the program there, the deleted configuration file is no reason to install anything again.
    subject.holds_up("remove", "nano")
    subject.cut_off("remove nano", "test -e /root/waits")
    operation = subject.settled()
    subject.inside("touch /root/go")
    receipt = subject.repair([operation["operationId"]])
    expect([(one["effect"], one["name"]) for one in receipt["plan"]["actions"]] == [("configure", "nano")],
           "dpkg only finishes what it had begun")


def same_plan(plan, again):
    """Nothing has changed in between, so an approval of the first one has to count for the second one."""
    for key in plan.keys() | again.keys():
        if key not in ("impact", "id") and plan.get(key) != again.get(key):
            print(f"     {key}\n       {json.dumps(plan.get(key))}\n       {json.dumps(again.get(key))}")
    expect(plan["id"] == again["id"], "the same request has the same plan")


def killed_alone(subject, package):
    """The package manager of a root is gone, and Scud and the root are still there."""
    program, moment = ("dpkg", UNPACKED) if subject.tool == "apt" else ("dnf5", BEGINS)
    heading(f"{subject.name}: {program} alone is killed")
    host, before = subject.lab.host(), subject.native()
    if program == "dnf5":
        subject.inside(f"{BEGUN} > /root/begun")
    plan = subject.plan(f"install {package}")
    same_plan(plan, subject.plan(f"install {package}"))
    subject.behind(f"install {package} --plan {plan['id']}", moment)
    print("     " + subject.lab.operator(f"sudo pkill --signal KILL --exact {program}; echo ended with $?").stdout.strip())
    result = subject.come_back()
    subject.says(result)
    if result["codes"] == ["stale-plan"]:
        same_plan(plan, subject.plan(f"install {package}"))
    expect(result["codes"][0] == "needs-repair" and subject.state() == "needs-repair", "Scud heard it and says that it needs repair")
    operation = result["payload"]["receipt"]
    compare(subject, operation, before, subject.inside(INCOMPLETE + " || true").splitlines() if subject.tool == "apt" else [])
    subject.repair([operation["operationId"]])
    if package not in subject.installed():
        subject.change(f"install {package}")
    expect(subject.lab.host() == host, "the host's packages are unchanged")


def every_one(lab, subjects):
    heading("One command updates Debian and Kali, and each has its own outcome")
    before = {subject.name: subject.native() for subject in subjects}
    done = lab.user("scud update --all --dry-run --json")
    roots = json.loads(done.stdout)["payload"]["roots"]
    plans = {one["target"]["name"]: ((one["payload"] or {}).get("plan") or {}).get("id") for one in roots}
    print(f"     {plans}")
    first, second = subjects
    result = json.loads(lab.user(f"scud update --all --json --plan {plans[first.name]}").stdout)
    ends = {one["target"]["name"]: one["status"] for one in result["payload"]["roots"]}
    print(f"     {result['status']} {ends}")
    expect(result["status"] == "partial" and ends[first.name] == "success" and ends[second.name] != "success",
           "the approved one is updated, the other one is not, and the whole is no success")
    expect(first.native() != before[first.name] and second.native() == before[second.name], "as their own package managers say")
    result = json.loads(lab.user(f"scud update --all --json --plan {plans[second.name]}").stdout)
    ends = {one["target"]["name"]: one["status"] for one in result["payload"]["roots"]}
    print(f"     {result['status']} {ends}")
    expect(ends == {first.name: "unchanged", second.name: "success"}, "after that the other one is updated too")


def check_others(lab):
    started = time.monotonic()
    subjects = [Broken(lab, distribution) for distribution in (DEBIAN, KALI)]
    every_one(lab, subjects)
    for subject in subjects:
        another(subject)
    first, last = subjects
    # The other one also takes every volume that is left, and with it whatever still uses one.
    lab.scud(f"remove {first.name} --yes")
    last.retire()
    print(f"{time.monotonic() - started:.0f} seconds")
    for distribution, package in ((UBUNTU, "gdb"), (FEDORA, "emacs-nw")):
        subject = Broken(lab, distribution)
        killed_alone(subject, package)
        if distribution is FEDORA:
            full_records(subject, "cmake")
        subject.retire()
    print(f"{time.monotonic() - started:.0f} seconds")


def check_repair(lab, small=None):
    """`small` makes another user whose Podman has a small disk of its own, and says where that is."""
    started = time.monotonic()
    ubuntu = Broken(lab, UBUNTU)
    stopped(ubuntu)
    without_files(ubuntu)
    lost_network(ubuntu, "gdb")
    full_records(ubuntu, "ruby")
    fedora = Broken(lab, FEDORA)
    rpm(fedora)
    lost_network(fedora, "tree")
    print(f"{time.monotonic() - started:.0f} seconds")
    if small:
        other, disk = small()
        for distribution, moment in ((UBUNTU, UNPACKED), (FEDORA, TWICE)):
            subject = Broken(other, distribution)
            full_disk(subject, disk, moment)
            subject.retire()
    print(f"{time.monotonic() - started:.0f} seconds")


def before_power_cut(lab, distribution):
    """Leaves a root in the middle of an update."""
    heading(f"The power fails while the packages of {distribution.name} change")
    subject = Broken(lab, distribution)
    before = subject.native()
    plan = subject.plan("update --no-checkpoint")
    moment = TWICE if subject.tool == "dnf" else UNPACKED
    if subject.tool == "apt":
        # There are few packages, and the update must not be over before the power fails.
        subject.holds_up("update", "hello")
        # That can be the first package, and then dpkg unpacks none before it.
        moment = f"test -e /root/waits || {UNPACKED}"
    lab.user(f"nohup scud update --no-checkpoint --env {subject.name} --plan {plan['id']} > /dev/null 2>&1 & "
             f"until podman exec {subject.root} sh -c {shlex.quote(moment)} 2> /dev/null; do :; done")
    return subject, before


def after_power_cut(subject, before, native):
    lab = subject.lab
    expect(lab.operator("pacman -Q").stdout == native, "the packages of the host are the same")
    left = json.loads(lab.user("scud history --json").stdout)["payload"]["operations"][-1]
    expect(left["outcome"] is None, "the operation is still in the record, without an outcome")
    expect(subject.scud("install nano --dry-run")["codes"] == ["plan-blocked"], "nothing else can be planned")
    operation = subject.settled()
    if operation["outcome"]["changes"] == [] and not (subject.tool == "apt" and subject.inside(INCOMPLETE)):
        expect(subject.native() == before, "nothing had reached the disk but a log, and the root has its packages of before")
        return
    expect(operation["outcome"]["state"] == "needs-repair", "it needs repair")
    if subject.tool == "apt":
        subject.inside("touch /root/go")
    names = subject.inside(INCOMPLETE).splitlines() if subject.tool == "apt" else []
    print(f"     dpkg has {len(names)} incomplete packages")
    compare(subject, operation, before, names)
    if subject.tool == "apt" and not names and subject.scud("repair --dry-run")["status"] == "unchanged":
        # The disk can have some packages with all of their files, and the others as they were.
        subject.nothing_left([operation["operationId"]])
        subject.whole([])
        if subject.scud("update --dry-run")["status"] != "unchanged":
            subject.change("update --no-checkpoint")
        return
    subject.repair([operation["operationId"]])
