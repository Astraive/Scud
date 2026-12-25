"""Fetch package lists and update the whole system with Scud in throw-away copies of the pinned root.

The repository of `lifecycle.py` is also the mirror here: `offer` publishes a new list there, and nothing but Scud
brings that list to pacman.
"""
import json
import time

from arch_root import digest, enter, fingerprint
from lifecycle import Lab, actions, expect, heading

SYNC = "var/lib/pacman/sync"
TESTER = ("setpriv", "--reuid=tester", "--regid=tester", "--clear-groups", "env", "HOME=/home/tester")
FAILING_HOOK = """[Trigger]
Operation = Upgrade
Type = Package
Target = scud-*
[Action]
When = PostTransaction
Exec = /usr/bin/false
"""
# pacman does not run a hook without its dependency, and reports a success all the same.
UNMET_HOOK = FAILING_HOOK.replace("Exec = /usr/bin/false", "Depends = scud-nowhere\nExec = /usr/bin/true")
WAITING_HOOK = """[Trigger]
Operation = Upgrade
Type = Package
Target = scud-*
[Action]
When = PreTransaction
Exec = /usr/bin/sleep 600
"""
SLOW_UPGRADE = "post_upgrade() {\n  touch /root/started\n  while [ ! -e /root/go ]; do sleep 0.1; done\n}\n"


class Mirror(Lab):
    """The lab with some packages installed, and newer ones that no list has yet."""

    def __init__(self, root):
        super().__init__(root)
        self.package("scud-held", "1-1")
        self.publish()
        self.pacman("-S", "scud-tool", "scud-old", "scud-unrelated", "scud-held")
        self.pacman("-D", "--asdeps", "scud-old")
        enter(root, "useradd", "--create-home", "tester")

    def newer(self):
        self.package("scud-lib", "2-1")
        # A new dependency, and another packaged configuration than the one that was changed.
        self.package("scud-tool", "2-1", "depend = scud-lib>=2", "depend = scud-own", "depend = scud-later",
                     "backup = etc/scud-tool.conf", files={"etc/scud-tool.conf": "packaged again\n"})
        self.package("scud-later", "1-1")
        self.package("scud-held", "2-1")
        self.offer()

    def offer(self):
        self.sh("cd /srv/lab; repo-add -q lab.db.tar.gz *.pkg.tar.zst; touch -d @$(date +%s) lab.db.tar.gz")

    def refresh(self, **options):
        # The other repositories are Arch's own, at the pinned date.
        result = self.scud("sources", "refresh", network=True, **options)
        expect(result["status"] == "success", "scud sources refresh fetches the lists")
        return {index["repository"]: index["publishedAt"] for index in result["payload"]["indexes"]}

    def preview(self, **options):
        result = self.scud("update", "--dry-run", **options)
        expect(result["status"] == "success", "there is an applicable update")
        return result["payload"]["plan"]

    def update(self, plan, *options):
        return self.scud("update", "--plan", plan["id"], *options)

    def lists(self, directory=SYNC):
        return {path.stem: digest(path) for path in (self.root / directory).resolve().glob("*.db")}

    def outdated(self):
        return enter(self.root, "pacman", "-Qu", check=False).stdout.splitlines()

    def ignore(self, *names):
        config = self.root / "etc/pacman.conf"
        config.write_text(config.read_text().replace("[options]\n", f"[options]\nIgnorePkg = {' '.join(names)}\n", 1))


def fetched(root):
    """The set that Scud's link names, seen from outside the root."""
    lists = root / "var/lib/scud/lists"
    return lists / (lists / "native").readlink() / "sync"


def independent(lab):
    """What pacman itself would update to, asked without Scud: the way of checkupdates."""
    lab.sh("rm -rf /root/other; mkdir -p /root/other; chmod 755 /root /root/other", network=True)
    lab.sh("pacman --dbpath /root/other --logfile /dev/null -Sy; rm -r /root/other/local;"
           "ln -s /var/lib/pacman/local /root/other/local", network=True)
    return enter(lab.root, "pacman", "--dbpath", "/root/other", "-Sup", "--print-format", "%n %v %f %h").stdout.splitlines()


def lists(root):
    heading("Update: the fetched lists and pacman's own")
    lab = Mirror(root)
    lab.ignore("scud-held")
    result = lab.scud("update")
    plan = result["payload"]["plan"]
    expect((result["code"], plan["blockers"][0]["code"], plan["actions"]) == ("plan-blocked", "package-lists", []),
           f"without fetched lists there is no update: {plan['blockers'][0]['message']}")
    lab.newer()
    before, installed, own = fingerprint(root), lab.installed(), lab.lists()
    old = {i["repository"]: i["publishedAt"] for i in lab.scud("search", "scud-lib")["payload"]["indexes"]}
    expect(lab.scud("sources", "refresh", user=TESTER)["code"] == "permission-denied", "fetching lists needs root")
    # An administrator with a strict umask still fetches for everybody. A preview by another user follows below.
    new = lab.refresh(user=("sh", "-c", 'umask 077; exec "$@"', "sh"))
    print(json.dumps({"pacman": old, "fetched": new}, indent=2))
    expect(new["lab"] >= old["lab"] and lab.lists(fetched(root)) != own, "the fetched lists are newer")
    expect({name: value for name, value in lab.lists(fetched(root)).items() if name != "lab"}
           == {name: value for name, value in own.items() if name != "lab"}, "the other repositories have their pinned lists")
    expect((fingerprint(root), lab.installed()) == (before, installed),
           "pacman's lists, packages, lock and log are the same as before the fetch")
    mirror = root / "srv/lab/lab.db"
    kept, held = lab.lists(fetched(root)), mirror.rename(mirror.with_suffix(".away"))
    failed = lab.scud("sources", "refresh", network=True)
    held.rename(mirror)
    expect((failed["exit"], failed["code"]) == (7, "backend-unavailable") and lab.lists(fetched(root)) == kept,
           "a mirror without the list: the fetch fails, and the complete set of before is still there")
    again = lab.scud("install", "scud-other", "--dry-run")
    expect(again["status"] == "success" and [a["name"] for a in again["payload"]["plan"]["actions"]] == ["scud-other"],
           "an installation still uses pacman's own lists, which fit the installed packages")

    plan = lab.preview()
    print(json.dumps(plan, indent=2))
    expect(sorted(actions(plan)) == sorted([
        ("upgrade", "scud-lib", "1-1", "2-1", "dependency"), ("install", "scud-later", None, "1-1", "dependency"),
        ("upgrade", "scud-tool", "1-1", "2-1", "explicit"), ("install", "scud-new", None, "1-1", "dependency"),
        ("remove", "scud-old", "1-1", None, "dependency")]),
        "the plan has every update, a new dependency and a replacement, which keeps the reason of the old package")
    files = sorted(f"{a['name']} {a['afterVersionRaw']} {a['artifact']['fileName']} {a['artifact']['sha256']}"
                   for a in plan["actions"] if a["artifact"])
    expect(files == sorted(independent(lab)), "these are the files that pacman selects for a complete update by itself")
    expect(plan["synchronizes"] and plan["inputs"]["packageLists"] == lab.lists(fetched(root)),
           "the plan says that pacman's lists change, and names the new ones by SHA-256")
    expect(any("scud-held: ignoring package upgrade (1-1 => 2-1)" in text for text in plan["remarks"]),
           f"what the administrator holds back is shown: {plan['remarks']}")
    expect(lab.preview(user=TESTER) == plan, "an ordinary user gets the same plan")
    expect((fingerprint(root), lab.installed()) == (before, installed), "no preview changed a native file")
    print(enter(root, "/opt/scud", "update", "--dry-run").stdout)

    config = root / "etc/pacman.conf"
    plain = config.read_text()
    config.write_text(plain.replace("[lab]\n", "[lab]\nUsage = Search Install Upgrade\n"))
    lab.refresh()
    result = lab.scud("update")
    blocker = result["payload"]["plan"]["blockers"][0]
    expect(result["code"] == "plan-blocked" and "its `Usage`" in blocker["message"],
           f"a repository that pacman never synchronizes is named: {blocker['message']}")
    config.write_text(plain)


def interventions(root):
    heading("Update: something has to be settled first")
    lab = Mirror(root)
    lab.newer()
    lab.package("scud-foreign", "1-1", "depend = scud-lib=1-1")
    lab.pacman("-U", "/srv/lab/scud-foreign-1-1-any.pkg.tar.zst")
    lab.sh("rm /srv/lab/scud-foreign-*")
    lab.offer()
    lab.refresh()
    native = fingerprint(root)

    def blocked(code, text):
        result = lab.scud("update")
        plan = result["payload"]["plan"]
        expect((result["exit"], result["code"], plan["actions"]) == (2, "plan-blocked", [])
               and plan["blockers"][0]["code"] == code and text in plan["blockers"][0]["message"],
               f"no update, not even of the rest: {plan['blockers'][0]['message']}")
        expect(lab.update(plan)["code"] == "plan-blocked" and fingerprint(root) == native,
               "its ID approves nothing, and pacman's lists and packages are as before")

    # No repository has scud-foreign, so only a person can decide about it.
    blocked("required-by", "required by scud-foreign")
    expect(lab.approve("remove", "scud-foreign")["status"] == "success", "somebody decides and removes that package")
    lab.package("scud-unrelated", "2-1", "depend = scud-virtual")
    lab.offer()
    lab.refresh()
    native = fingerprint(root)
    blocked("provider-choice", "2 providers available for scud-virtual")
    expect(lab.approve("install", "scud-first")["status"] == "success", "somebody chooses a provider")
    expect(lab.update(lab.preview())["status"] == "success", "then the same update works")


def partial(root):
    heading("Update: no partial one")
    lab = Mirror(root)
    lab.newer()
    lab.refresh()
    old = lab.preview()
    # pacman's own lists are newer than the packages, as after `pacman -Sy` alone.
    lab.package("scud-unrelated", "2-1")
    # Lists have dates in whole seconds.
    time.sleep(1.1)
    lab.publish()
    native, log = fingerprint(root), lab.log()
    for name in ("scud-lib", "scud-unrelated", "scud-other"):
        result = lab.scud("install", name)
        blocker = result["payload"]["plan"]["blockers"][0]
        expect((result["code"], blocker["code"]) == ("plan-blocked", "partial-upgrade")
               and "`scud sources refresh` and `scud update`" in blocker["message"], f"{name}: {blocker['message']}")
        expect(lab.scud("install", name, "--plan", result["payload"]["plan"]["id"])["code"] == "plan-blocked",
               f"{name}: its ID approves nothing")
    result = lab.scud("update", "--plan", old["id"])
    blocker = result["payload"]["plan"]["blockers"][0]
    expect(blocker["code"] == "package-lists" and "newer than the fetched one" in blocker["message"],
           f"no update goes back to older lists: {blocker['message']}")
    expect((fingerprint(root), lab.log()) == (native, log),
           "pacman was asked for no synchronization and no change: its log, lists and packages are the same")

    lab.refresh()
    plan = lab.preview()
    expect("scud-unrelated" in [a["name"] for a in plan["actions"]] and not plan["synchronizes"],
           "after a new fetch there is one complete plan, and pacman has its lists already")
    refused = lab.scud("update", "--plan", old["id"])
    expect((refused["code"], fingerprint(root)) == ("stale-plan", native),
           f"the plan of the older lists is void: {refused['diagnostics'][0]['message']}")
    expect(lab.update(plan)["status"] == "success" and lab.outdated() == [], "the complete update works")
    expect(lab.approve("install", "scud-other")["status"] == "success", "and then the installation")


def applies(root):
    heading("Update: the whole system")
    lab = Mirror(root)
    lab.ignore("scud-held")
    lab.newer()
    (root / "etc/scud-tool.conf").write_text("changed\n")
    lab.refresh()
    plan = lab.preview()
    planned = lab.lists(fetched(root))
    # The mirror moves on between the approval and the change.
    lab.package("scud-unrelated", "2-1")
    lab.offer()
    before, own = lab.installed(), lab.lists()
    # Another program takes the lock after Scud's last look, just before the real pacman wants it.
    pacman, real, lock = root / "usr/bin/pacman", root / "usr/bin/pacman.real", root / "var/lib/pacman/db.lck"
    pacman.rename(real)
    pacman.write_text('#!/bin/sh\ncase "$*" in *" -Syyu"*) touch /var/lib/pacman/db.lck ;; esac\nexec /usr/bin/pacman.real "$@"\n')
    pacman.chmod(0o755)
    busy = lab.scud("update", "--plan", plan["id"], "--wait", "1")
    print(json.dumps(busy["payload"]["receipt"]["outcome"], indent=2))
    expect((busy["exit"], busy["code"]) == (7, "backend-busy") and lock.exists()
           and busy["payload"]["receipt"]["outcome"]["state"] == "not-applied"
           and (lab.lists(), lab.installed()) == (own, before),
           f"pacman finds its lock held: its lists and packages stay as they are: {busy['diagnostics'][0]['message']}")
    lock.unlink()
    real.rename(pacman)
    log = lab.log()
    result = lab.update(plan)
    receipt = result["payload"]["receipt"]
    print(json.dumps(receipt | {"plan": "as above"}, indent=2))
    expect((result["exit"], receipt["outcome"]["state"]) == (0, "succeeded"), "the approved update is made")

    def row(package):
        return package and (package["versionRaw"], package["reason"])

    found = {(c["after"] or c["before"])["name"]: (row(c["before"]), row(c["after"])) for c in receipt["outcome"]["changes"]}
    after = lab.installed()
    expect(found == {a["name"]: (before.get(a["name"]), after.get(a["name"])) for a in plan["actions"]},
           "every planned transition is accounted for, and nothing else changed")
    expect({a["name"]: a["afterVersionRaw"] for a in plan["actions"]}
           == {name: after.get(name, (None,))[0] for name in found}, "with the planned versions")
    expect(lab.lists() == planned and "scud-unrelated" not in found,
           "pacman has exactly the lists of the plan, although the mirror had newer ones")
    new = lab.log()[len(log):]
    expect(new.count(f"scud-{receipt['operationId']}-") == 1 and new.count("synchronizing package lists") == 1
           and new.count("transaction completed") == 1, "one pacman run took over the lists and made the update")
    expect(lab.outdated() == ["scud-held 1-1 -> 2-1 [ignored]"], "only the package that is held back is older now")

    pending = "/etc/scud-tool.conf.pacnew"
    expect(receipt["completion"]["newConfiguration"] == [pending] and result["code"] == "configuration-pending"
           and result["diagnostics"][0]["severity"] == "warning" and (root / pending[1:]).exists()
           and (root / "etc/scud-tool.conf").read_text() == "changed\n",
           f"a decision about configuration is open: {result['diagnostics'][0]['message']}")
    expect(pending in enter(root, "/opt/scud", "history").stdout, "scud history still shows it")
    again = lab.scud("update", "--plan", plan["id"])
    expect((again["exit"], again["payload"]["receipt"]["outcome"]["state"]) == (3, "unchanged"), "a repetition changes nothing")

    heading("Update: only the lists are new")
    lab.package("scud-unrelated", "1-1")
    lab.sh("rm /srv/lab/scud-unrelated-2-1-*")
    lab.package("scud-fresh", "1-1")
    lab.offer()
    expect(lab.scud("install", "scud-fresh")["code"] == "package-not-found", "pacman does not know the new package")
    lab.refresh()
    plan = lab.preview()
    expect((plan["actions"], plan["synchronizes"]) == ([], True), "the plan has no package and says that the lists change")
    result = lab.update(plan)
    expect((result["status"], result["payload"]["receipt"]["outcome"]["changes"]) == ("success", [])
           and lab.lists() == lab.lists(fetched(root)), "pacman has the new lists")
    expect(lab.approve("install", "scud-fresh")["status"] == "success", "and the new package can be installed")

    (root / "etc/pacman.d/hooks").mkdir(exist_ok=True)
    for version, hook, text in (("3-1", FAILING_HOOK, "command failed to execute correctly"),
                                ("4-1", UNMET_HOOK, "unable to run hook zz-last.hook: could not satisfy dependencies")):
        heading(f"Update: {text}")
        (root / "etc/pacman.d/hooks/zz-last.hook").write_text(hook)
        lab.package("scud-unrelated", version)
        lab.offer()
        lab.refresh()
        result = lab.update(lab.preview())
        receipt = result["payload"]["receipt"]
        print(json.dumps({key: receipt[key] for key in ("completion", "outcome")}, indent=2))
        expect(receipt["completion"]["succeeded"] and lab.installed()["scud-unrelated"][0] == version,
               "pacman reported a success, and the package is there")
        expect((result["exit"], result["code"]) == (6, "needs-repair") and text in receipt["outcome"]["problems"][0],
               f"the hook keeps it from being one: {receipt['outcome']['problems'][0]}")


def interrupted(root):
    heading("Update: interrupted")
    lab = Mirror(root)
    lab.sh("touch /root/go; pacman -S --noconfirm scud-slow; rm /root/go /root/started")
    lab.newer()
    lab.package("scud-slow", "2-1", "depend = scud-lib", script=SLOW_UPGRADE)
    # pacman updates this one after it has updated scud-slow.
    lab.package("scud-unrelated", "2-1", "depend = scud-slow")
    lab.offer()
    lab.refresh()
    plan = lab.preview()
    names = [a["name"] for a in plan["actions"]]

    # First between the two halves of pacman's run: it has the new lists and has changed no package.
    (root / "etc/pacman.d/hooks").mkdir(exist_ok=True)
    hook = root / "etc/pacman.d/hooks/waiting.hook"
    hook.write_text(WAITING_HOOK)
    installed = lab.installed()
    lab.sh(f"""
        /opt/scud update --plan {plan['id']} --json > /root/first & scud=$!
        while ! pgrep -x sleep > /dev/null; do sleep 0.05; done
        kill -9 $scud; pkill -9 -x pacman
        wait $scud || true
        rm /var/lib/pacman/db.lck
    """)
    hook.unlink()
    result = lab.scud("reconcile")
    [receipt] = result["payload"]["operations"]
    problems = " ".join(receipt["outcome"]["problems"])
    expect((receipt["outcome"]["state"], receipt["outcome"]["changes"], lab.installed()) == ("needs-repair", [], installed)
           and "lists may be the new ones already" in problems and lab.lists() == lab.lists(fetched(root)),
           f"no package changed, but a hook had begun, and the record says so: {problems}")
    blocked = lab.scud("install", "scud-other")
    expect(blocked["payload"]["plan"]["blockers"][0]["code"] == "partial-upgrade",
           "with the new lists nothing can be installed before the update")
    plan = lab.preview()
    expect([a["name"] for a in plan["actions"]] == names, "the same update is still possible")

    # Then in the middle of the packages.
    lab.sh(f"""
        /opt/scud update --plan {plan['id']} --json > /root/first & scud=$!
        while [ ! -e /root/started ]; do sleep 0.05; done
        kill -9 $scud; pkill -9 -x pacman; touch /root/go
        wait $scud || true
        rm /var/lib/pacman/db.lck
        /opt/scud update --json --dry-run > /root/preview
        /opt/scud update --json --plan $(jq -r .payload.plan.id /root/preview) > /root/next || true
        /opt/scud reconcile --json > /root/reconciled || true
    """)

    def read(name):
        return json.loads((root / "root" / name).read_text())

    expect(read("next")["diagnostics"][0]["code"] == "operation-unresolved",
           "Scud and pacman were killed halfway: no other change starts before somebody has looked")
    result = read("reconciled")
    [receipt] = result["payload"]["operations"]
    print(json.dumps(receipt["outcome"], indent=2))
    changed = {(c["after"] or c["before"])["name"] for c in receipt["outcome"]["changes"]}
    expect(result["diagnostics"][0]["code"] == "needs-repair" and {"scud-lib", "scud-slow"} <= changed < set(names),
           f"only {len(changed)} of {len(names)} changes were made, and the record has each of them")
    expect(any("expected scud-unrelated 2-1 (explicit), found scud-unrelated 1-1" in text
               for text in receipt["outcome"]["problems"]), "it names what is missing")
    blocked = lab.scud("install", "scud-other")
    expect(blocked["payload"]["plan"]["blockers"][0]["code"] == "partial-upgrade",
           "nothing can be installed on the half-updated system")
    plan = lab.preview()
    expect(sorted(a["name"] for a in plan["actions"]) == sorted(set(names) - changed), "the way on is the rest of the update")
    expect(lab.update(plan)["status"] == "success" and lab.outdated() == [], "after that the system is complete")


STEPS = (lists, interventions, partial, applies, interrupted)
