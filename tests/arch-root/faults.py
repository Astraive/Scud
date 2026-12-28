"""Let a change fail in the ways of a workstation, and finish it with `scud repair`, in throw-away copies of the root.

What happened is always asked of pacman itself, its log and the files, and never of Scud alone.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import time

from arch_root import enter, fingerprint
from lifecycle import LAST_HOOK, SLOW, WAIT, Lab, actions, expect, heading
from updates import SLOW_UPGRADE, TESTER, Mirror, fetched

DISK = "/opt/full"
RECORDS = "/var/lib/scud"
LOCK = "var/lib/pacman/db.lck"
FILL = "post_install() {{\n  head -c 100M /dev/zero > {}/filler\n}}\n"
# The script has done its work, and pacman ends before it comes to the next package.
LAST_WORDS = "post_upgrade() {\n  kill -9 $PPID\n}\n"


def small_disk(root, name, size):
    """A file system of its own. Every program that is started with the returned words sees it at one place."""
    enter(root, "sh", "-euc", f"truncate --size {size} /root/{name}; mkfs.ext4 -q -m 0 /root/{name}")
    return lambda place: ("sh", "-euc", f"mkdir -p {place}; mount -o loop /root/{name} {place}; exec \"$@\"", "sh")


def told(result):
    return " ".join(one["message"] for one in result["diagnostics"])


def repair(lab, *options, **more):
    """Previews a repair and applies exactly that plan."""
    shown = lab.scud("repair", "--dry-run", **more)
    expect(shown["status"] == "success", "there is an applicable repair")
    return lab.scud("repair", "--plan", shown["payload"]["plan"]["id"], *options, **more)


def show(result):
    payload = result["payload"] or {}
    print(json.dumps({"exit": result["exit"], "codes": [one["code"] for one in result["diagnostics"]],
                      "outcome": (payload.get("receipt") or {}).get("outcome")}, indent=2))


class Watched:
    """Compares what Scud says about a change with what pacman and its log have."""

    def __init__(self, lab):
        self.lab, self.before, self.log = lab, lab.installed(), lab.log()

    def started(self):
        return "transaction started" in self.lab.log()[len(self.log):]

    def differences(self):
        now = self.lab.installed()
        return {name for name in {*self.before, *now} if self.before.get(name) != now.get(name)}

    def untouched(self, claim):
        expect(not self.started() and self.differences() == set(), claim)

    def agrees(self, outcome):
        found = {(one["after"] or one["before"])["name"] for one in outcome["changes"]}
        expect(found == self.differences() != set(), f"the receipt has every difference that pacman has: {sorted(found)}")


def full_disk(root):
    heading("A full disk of the packages")
    lab = Lab(root)
    on_disk = small_disk(root, "disk", "24M")(DISK)
    path = DISK[1:]
    lab.package("scud-huge", "1-1", files={f"{path}/huge": "x" * 40_000_000})
    lab.package("scud-fill", "1-1", script=FILL.format(DISK))
    lab.package("scud-room", "1-1", "depend = scud-fill", files={f"{path}/room": "x" * 3_000_000})
    lab.package("scud-more", "1-1", "depend = scud-room")
    lab.publish()

    watched = Watched(lab)
    result = lab.approve("install", "scud-huge", user=on_disk)
    show(result)
    expect((result["code"], result["exit"]) == ("not-applied", 7) and "not enough free disk space" in told(result),
           "pacman sees by itself that a package is too large, and Scud names that")
    watched.untouched("nothing was begun")
    expect(lab.scud("repair")["status"] == "unchanged", "and there is nothing to repair")

    watched = Watched(lab)
    result = lab.approve("install", "scud-more", user=on_disk)
    show(result)
    outcome = result["payload"]["receipt"]["outcome"]
    expect((result["code"], result["exit"], outcome["state"]) == ("needs-repair", 6, "needs-repair")
           and "No space left on device" in told(result), "the disk fills up while the packages change: no success")
    watched.agrees(outcome)
    expect("scud-more" not in lab.installed(), "pacman did not come to the last package")
    first = result["payload"]["receipt"]["operationId"]

    again = repair(lab, user=on_disk)
    show(again)
    expect(again["code"] in ("needs-repair", "not-applied"), "on the same full disk a repair is no success either")
    enter(root, *on_disk, "rm", f"{DISK}/filler")
    preview = lab.scud("repair", "--dry-run", user=on_disk)["payload"]
    expect(first in preview["repairs"] and {(a["effect"], a["name"]) for a in preview["plan"]["actions"]}
           == {("reinstall", "scud-fill"), ("reinstall", "scud-room"), ("install", "scud-more")},
           "with room, both packages are installed again, and the one that somebody had asked for comes after them")
    result = lab.scud("repair", "--plan", preview["plan"]["id"], user=on_disk)
    expect(result["status"] == "success" and first in result["payload"]["receipt"]["repairs"], "and that is a success")
    size = enter(root, *on_disk, "stat", "-c", "%s", f"{DISK}/room").stdout.strip()
    expect(size == "3000000", "the file has all of its contents")

    heading("A full disk for what Scud writes down")
    lab.package("scud-hog", "1-1", script=FILL.format(RECORDS))
    lab.publish()
    recorded = small_disk(root, "records", "8M")(RECORDS)
    enter(root, *recorded, "sh", "-c", f"head -c 100M /dev/zero > {RECORDS}/filler", check=False)
    watched = Watched(lab)
    result = lab.approve("install", "scud-unrelated", user=recorded)
    show(result)
    expect(result["code"] == "journal-unusable" and "No space left on device" in told(result), "without a record: refused")
    expect("-S --needed" not in lab.log()[len(watched.log):], "pacman was not even started for the change")
    watched.untouched("and no package changed")
    enter(root, *recorded, "rm", f"{RECORDS}/filler")
    expect(lab.approve("install", "scud-unrelated", user=recorded)["status"] == "success", "with room it works")

    watched = Watched(lab)
    result = lab.approve("install", "scud-hog", user=recorded)
    show(result)
    codes = [one["code"] for one in result["diagnostics"]]
    expect(codes == ["operation-unresolved", "journal-unusable"] and result["payload"]["receipt"]["outcome"] is None,
           "the disk fills up during the change: Scud claims no outcome that it could not write down")
    expect(lab.approve("install", "scud-other", user=recorded)["code"] == "operation-unresolved", "nothing else starts")
    enter(root, *recorded, "rm", f"{RECORDS}/filler")
    result = lab.scud("reconcile", user=recorded)
    [operation] = result["payload"]["operations"]
    print(json.dumps(operation["outcome"], indent=2))
    watched.agrees(operation["outcome"])
    expect(operation["outcome"]["state"] == "needs-repair" and "last hooks" in operation["outcome"]["problems"][0],
           "with room, `scud reconcile` finds it, and what nobody saw is still no success")
    result = repair(lab, user=recorded)
    expect(result["status"] == "success" and result["payload"]["receipt"]["repairs"] == [operation["operationId"]],
           "a repair settles it")

    heading("No room for what pacman prints")
    full = ("sh", "-euc", 'mount -t tmpfs -o size=256k tmpfs /tmp; exec timeout 60 "$@"', "sh")
    result = lab.scud("install", "scud-other", "--dry-run", user=full)
    show(result)
    expect((result["code"], result["exit"]) == ("no-space-left", 7), "Scud says so, and nobody waits for a question")


class Web(ThreadingHTTPServer):
    """The mirror of the lab over HTTP. `budget` is how many answers it gives before the network is gone. With
    `is_torn`, the last of them breaks off in the middle."""

    def __init__(self, lab):
        super().__init__(("127.0.0.1", 0), Answer)
        self.directory, self.budget, self.is_torn, self.refused = lab.repository, None, False, 0
        self.guard = threading.Lock()
        threading.Thread(target=self.serve_forever, daemon=True).start()
        config = lab.root / "etc/pacman.conf"
        config.write_text(config.read_text().replace("Server = file:///srv/lab",
                                                     f"Server = http://127.0.0.1:{self.server_port}"))


class Answer(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        server = self.server
        with server.guard:
            budget = server.budget
            if budget == 0:
                server.refused += 1
                self.close_connection = True
                return
            if budget is not None:
                server.budget -= 1
        file = server.directory / self.path.rsplit("/", 1)[1]
        if not file.exists():
            self.send_error(404)
            return
        contents = file.read_bytes()
        self.send_response(200)
        self.send_header("Content-Length", str(len(contents)))
        self.send_header("Last-Modified", self.date_time_string(file.stat().st_mtime))
        self.end_headers()
        if server.is_torn and budget == 1:
            self.close_connection = True
            contents = contents[:len(contents) // 2]
        self.wfile.write(contents)


def lost_network(root):
    heading("The network goes away")
    lab = Mirror(root)
    web = Web(lab)
    lab.package("scud-bulk", "1-1", "depend = scud-lib", files={f"usr/share/scud-bulk/{n}": str(n) * 99 for n in range(999)})
    lab.newer()
    lab.package("scud-other", "2-1", "depend = scud-bulk")
    lab.offer()
    lab.refresh()
    kept, own = lab.lists(fetched(root)), lab.lists()

    lab.package("scud-unrelated", "2-1")
    lab.offer()
    web.budget = 0
    result = lab.scud("sources", "refresh", network=True)
    show(result)
    expect((result["code"], result["exit"]) == ("backend-unavailable", 7) and web.refused > 0,
           "while lists are fetched: it fails")
    expect((lab.lists(fetched(root)), lab.lists()) == (kept, own), "and both sets of lists are complete and the old ones")

    plan = lab.preview()
    files = [a["artifact"]["fileName"] for a in plan["actions"] if a["artifact"]]
    watched = Watched(lab)
    web.budget, web.is_torn = 3, True
    result = lab.scud("update", "--plan", plan["id"], network=True)
    show(result)
    expect(result["code"] == "backend-unavailable" and any(name in told(result) for name in files),
           f"while packages are downloaded: {result['diagnostics'][0]['message']}")
    watched.untouched("no transaction was started and no package changed")
    expect(lab.lists() == own and lab.scud("history")["payload"]["operations"] == [], "nor pacman's lists or the record")

    # Every package and its signature, and nothing after that.
    for path in (root / "var/cache/pacman/pkg").glob("scud-*"):
        path.unlink()
    web.budget, web.is_torn = 2 * len(files), False
    result = lab.scud("update", "--plan", plan["id"], network=True)
    expect(web.budget == 0, "the network goes away with the last of the files")
    expect(result["status"] == "success" and lab.outdated() == [], "and the same approved update ends normally")
    expect(lab.lists() == kept, "with the lists of the plan")


def cut_off(lab, script, *words):
    """Ends pacman and Scud in the middle, and does what an administrator has to do."""
    lab.sh(f"""rm -f /root/started /root/go
        /opt/scud {' '.join(words)} --json > /root/first & scud=$!
        {script}
        wait $scud || true
        ! pgrep -x pacman; rm -f /{LOCK}; touch /root/go""")
    lab.scud("reconcile")
    return lab.scud("history")["payload"]["operations"][-1]


# Scud is killed too, as in a power cut. The other case is in `lifecycle.py`.
IN_A_SCRIPT = "while [ ! -e /root/started ]; do sleep 0.05; done; kill -9 $scud; pkill -9 -x pacman"
BY_ITSELF = "while kill -0 $scud 2> /dev/null; do sleep 0.05; done"


def complete(lab, names):
    """Asks pacman whether anything is missing or older than its lists."""
    expect(lab.outdated() == [], "`pacman -Qu` is empty")
    lost = enter(lab.root, "pacman", "-Qkq", *names, check=False).stdout
    expect(lost == "", f"`pacman -Qk` misses no file of {', '.join(sorted(names))}")


def half_updated(root, script):
    """A lab whose update ends with the package `scud-slow`. Another one comes after it."""
    lab = Mirror(root)
    lab.sh("touch /root/go; pacman -S --noconfirm scud-slow; rm /root/go /root/started")
    lab.newer()
    lab.package("scud-slow", "2-1", "depend = scud-lib", script=script)
    lab.package("scud-unrelated", "2-1", "depend = scud-slow")
    lab.offer()
    lab.refresh()
    return lab


def interrupted_update(root):
    heading("Repair: pacman ended between two packages of an update")
    lab = half_updated(root, LAST_WORDS)
    plan, watched = lab.preview(), Watched(lab)
    left = cut_off(lab, BY_ITSELF, "update", "--plan", plan["id"])
    outcome = left["outcome"]
    changed = {(one["after"] or one["before"])["name"] for one in outcome["changes"]}
    print(json.dumps(outcome["problems"], indent=2))
    watched.agrees(outcome)
    expect(outcome["state"] == "needs-repair" and "scud-slow" in changed and "scud-unrelated" not in changed,
           "the update has begun and not ended")
    expect(lab.scud("install", "scud-other")["code"] == "plan-blocked", "nothing can be installed on top of it")
    expect("scud-later" not in lab.installed(), "a new package did not have its turn yet")

    shown = lab.scud("repair", "--dry-run")["payload"]
    found = {a["name"]: (a["effect"], a["cause"]["kind"], a["afterVersionRaw"]) for a in shown["plan"]["actions"]}
    print(json.dumps(found, indent=2))
    expect(shown["repairs"] == [left["operationId"]], "the preview names the operation")
    expect(all(found[name][0] == "reinstall" for name in changed if name in lab.installed())
           and set(found) >= {"scud-lib", "scud-slow", "scud-unrelated"} and found["scud-unrelated"][2] == "2-1",
           "what was changed is installed again, and the rest of the update is made in the same transaction")
    expect(lab.scud("repair", "--dry-run", user=TESTER)["payload"]["plan"] == shown["plan"], "an ordinary user sees the same")
    print(enter(root, "/opt/scud", "repair", "--dry-run").stdout)

    obstacles(lab, shown["plan"])

    return lab, left


def obstacles(lab, plan):
    root = lab.root
    heading("Repair: something is in the way")
    lock = root / LOCK
    lock.touch()
    held, native = (lock.stat().st_ino, lock.stat().st_mtime_ns), fingerprint(root)
    result = lab.scud("repair", "--plan", plan["id"], "--wait", "0")
    [blocker] = result["payload"]["plan"]["blockers"]
    expect((result["exit"], result["code"], blocker["code"]) == (2, "stale-plan", "lock-left-behind")
           or (result["code"], blocker["code"]) == ("plan-blocked", "lock-left-behind"), blocker["message"])
    expect(lab.scud("repair", "--dry-run")["code"] == "plan-blocked", "a lock that nobody has blocks the plan")
    expect(lock.exists() and (lock.stat().st_ino, lock.stat().st_mtime_ns) == held and fingerprint(root) == native,
           "the lock is still there, and nothing else changed")
    lock.unlink()
    # In the same namespace, because only there Scud can see who has the lock.
    lab.sh(f"""mkfifo /root/answers; pacman -S scud-other < /root/answers > /dev/null 2>&1 & exec 3> /root/answers
        while [ ! -e /{LOCK} ]; do sleep 0.05; done
        /opt/scud repair --dry-run --wait 1 --json > /root/busy || true
        echo n >&3; wait""")
    busy = json.loads((root / "root/busy").read_text())
    print(f"     {told(busy)}")
    expect(busy["diagnostics"][0]["code"] == "backend-busy" and not lock.exists(), "a lock that pacman has is another matter")

    # `scud-later` is new with this update and was not installed yet.
    own = root / "usr/share/scud-later/version"
    own.parent.mkdir()
    own.write_text("mine\n")
    native, installed = fingerprint(root), lab.installed()
    result = lab.scud("repair", "--dry-run")
    [blocker] = result["payload"]["plan"]["blockers"]
    expect((result["code"], blocker["code"]) == ("plan-blocked", "conflict") and f"/{own.relative_to(root)}" in blocker["message"],
           blocker["message"])
    expect(own.read_text() == "mine\n" and fingerprint(root) == native, "the file and every native one are the same")
    # Without the package in pacman's cache nobody can know that before it is downloaded, and the preview says nothing.
    cache = root / "var/cache/pacman/pkg"
    for path in cache.glob("scud-later-*"):
        path.unlink()
    watched = Watched(lab)
    result = repair(lab)
    show(result)
    [blocker] = result["payload"]["plan"]["blockers"]
    expect(result["code"] == "stale-plan" and str(own.relative_to(root)) in blocker["message"],
           "after the download the approved plan is not applied, and the new one names the file")
    watched.untouched("pacman was not started")
    expect(own.read_text() == "mine\n" and lab.installed() == installed, "and it still is what it was")
    own.unlink()
    own.parent.rmdir()

    for path in [*cache.glob("scud-unrelated-2-1-*"), *lab.repository.glob("scud-unrelated-2-1-*")]:
        path.rename(root / "root" / path.name)
    watched = Watched(lab)
    result = repair(lab)
    expect(result["code"] == "backend-unavailable" and "scud-unrelated-2-1-any.pkg.tar.zst" in told(result), told(result))
    watched.untouched("without one of the files nothing begins")
    for path in (root / "root").glob("scud-unrelated-2-1-*"):
        path.rename(lab.repository / path.name)


def repaired(root):
    lab, left = interrupted_update(root)
    log = lab.log()
    # What ended pacman is still in the package, so the repair ends in the same way.
    interrupted = cut_off(lab, BY_ITSELF, "repair", "--plan", lab.scud("repair", "--dry-run")["payload"]["plan"]["id"])
    print(json.dumps(interrupted["outcome"], indent=2))
    expect(interrupted["outcome"]["state"] == "needs-repair" and interrupted["repairs"] == [left["operationId"]],
           "the repair itself is interrupted: that is no success")
    heading("Repair: again, and to the end")
    # Its packager has mended that, and somebody has fetched the list with pacman itself.
    lab.package("scud-slow", "2-2", "depend = scud-lib")
    time.sleep(1.1)
    lab.publish()
    result = repair(lab)
    receipt = result["payload"]["receipt"]
    print(json.dumps(receipt | {"plan": sorted(actions(receipt["plan"]))}, indent=2))
    expect((result["exit"], receipt["outcome"]["state"]) == (0, "succeeded"), "one approved repair ends as planned")
    expect(receipt["repairs"] == [left["operationId"], interrupted["operationId"]], "the receipt names both operations")
    complete(lab, [a["name"] for a in receipt["plan"]["actions"] if a["artifact"]])
    kept = next(one for one in lab.scud("history")["payload"]["operations"] if one["operationId"] == left["operationId"])
    expect(kept == left, "the old record is as it was")
    expect(lab.log()[len(log):].count(f"scud-{receipt['operationId']}-") == 1, "one pacman run did it")
    native = fingerprint(root)
    expect(lab.scud("repair")["status"] == "unchanged" and fingerprint(root) == native, "repeating it changes nothing")
    expect(lab.approve("install", "scud-other")["status"] == "success", "the system takes new packages again")


def killed(root):
    heading("Repair: pacman was killed in a script")
    lab = half_updated(root, SLOW_UPGRADE)
    left = cut_off(lab, IN_A_SCRIPT, "update", "--plan", lab.preview()["id"])
    expect(left["outcome"]["state"] == "needs-repair", "the update is not complete")
    log = lab.log()
    # The script waits for a file, which is there now.
    result = repair(lab)
    expect(result["status"] == "success" and result["payload"]["receipt"]["repairs"] == [left["operationId"]], "it is repaired")
    complete(lab, [a["name"] for a in result["payload"]["receipt"]["plan"]["actions"] if a["artifact"]])
    expect("reinstalled scud-slow (2-1)" in lab.log()[len(log):], "with that package once more, and so with its script")

    heading("Repair: pacman was killed in its last hook")
    (root / "etc/pacman.d/hooks").mkdir(exist_ok=True)
    (root / "etc/pacman.d/hooks/zz-last.hook").write_text(LAST_HOOK.replace("Install", "Install\nOperation = Upgrade"))
    hook = root / "root/last-hook"
    hook.write_text(f"#!/bin/sh\n{WAIT}touch /root/hook-finished\n")
    hook.chmod(0o755)
    left = cut_off(lab, IN_A_SCRIPT + "; pkill -9 last-hook", "install", "scud-other", "--plan",
                   lab.plan("install", "scud-other")["id"])
    expect(left["outcome"]["state"] == "needs-repair" and not (root / "root/hook-finished").exists(), "it did not finish")
    result = repair(lab)
    receipt = result["payload"]["receipt"]
    expect(result["status"] == "success" and actions(receipt["plan"]) == [("reinstall", "scud-other", "1-1", "1-1", "explicit")],
           "that one package is installed again")
    expect((root / "root/hook-finished").exists(), "and the hook has run to its end")
    complete(lab, ["scud-other"])
    (root / "etc/pacman.d/hooks/zz-last.hook").unlink()

    heading("A record that a power cut left empty")
    lab.package("scud-stops", "1-1", "depend = scud-own", script=SLOW)
    lab.publish()
    lab.sh(f"""rm -f /root/started /root/go
        /opt/scud install scud-stops --plan {lab.plan('install', 'scud-stops')['id']} --json > /root/first & scud=$!
        {IN_A_SCRIPT}; wait $scud || true; rm /{LOCK}; touch /root/go""")
    record = root / "var/lib/pacman/local/scud-stops-1-1/desc"
    kept = record.read_text()
    record.write_text("")
    native = fingerprint(root)
    listed = enter(root, "pacman", "-Qi", "scud-stops").stdout
    expect("Architecture    : None" in listed, "control: pacman lists the package and does not mind")
    result = lab.scud("reconcile")
    expect(result["code"] == "package-database-damaged" and "scud-stops-1-1" in told(result), told(result))
    expect(lab.scud("history")["payload"]["operations"][-1]["outcome"] is None and fingerprint(root) == native,
           "the operation stays open, and nothing was changed")
    record.write_text(kept)
    expect(lab.scud("reconcile")["code"] == "needs-repair" and repair(lab)["status"] == "success",
           "with the record it is settled as usual")


def hook(root, name, when, program, *lines):
    """A hook of pacman for every package of the test."""
    text = LAST_HOOK.replace("Operation = Install", "Operation = Install\nOperation = Remove")
    text = text.replace("PostTransaction", when).replace("/root/last-hook", program)
    path = root / f"etc/pacman.d/hooks/{name}.hook"
    path.parent.mkdir(exist_ok=True)
    path.write_text(text + "".join(f"{line}\n" for line in lines))
    return path


def settled_as_is(lab, operation):
    """Applies a repair that has nothing left to do."""
    plan = lab.scud("repair")["payload"]["receipt"]["plan"]
    result = lab.scud("repair", "--plan", plan["id"])
    return (result["status"], result["payload"]["receipt"]["repairs"]) == ("unchanged", [operation["operationId"]])


def nothing_left(root):
    heading("Repair: a package whose record pacman could not write again")
    lab = Mirror(root)
    lab.newer()
    lab.refresh()
    # pacman deletes the old record before it makes the directory of the new one.
    record = "/var/lib/pacman/local/scud-lib-2-1"
    full = ("strace", "-f", "-qq", "-o", "/dev/null", "-P", record, "-P", f"{record}/", "-e", "trace=mkdir", "-e",
            "inject=mkdir:error=ENOSPC")
    result = lab.scud("update", "--plan", lab.preview()["id"], user=full)
    show(result)
    left = result["payload"]["receipt"]
    expect(result["code"] == "needs-repair" and "scud-lib" not in lab.installed(), "it is not installed any more")
    result = repair(lab)
    receipt = result["payload"]["receipt"]
    print(json.dumps(sorted(actions(receipt["plan"])), indent=2, default=str))
    expect(result["status"] == "success" and receipt["repairs"] == [left["operationId"]]
           and ("install", "scud-lib", None, "2-1", "dependency") in actions(receipt["plan"]), "a repair installs it again")
    expect(lab.installed()["scud-lib"] == ("2-1", "dependency"), "and pacman has the reason that it had before")
    complete(lab, [a["name"] for a in receipt["plan"]["actions"] if a["artifact"]])

    program = root / "root/last-hook"
    program.write_text(f"#!/bin/sh\n{WAIT}touch /root/hook-finished\n")
    program.chmod(0o755)
    stop = IN_A_SCRIPT + "; pkill -9 last-hook"

    heading("Repair: pacman was killed in the last hook of a removal")
    last = hook(root, "zz-last", "PostTransaction", "/root/last-hook")
    left = cut_off(lab, stop, "remove", "scud-unrelated", "--plan", lab.plan("remove", "scud-unrelated")["id"])
    expect(left["outcome"]["state"] == "needs-repair" and "scud-unrelated" not in lab.installed(), "the package is gone")
    result = lab.scud("repair")
    [blocker] = result["payload"]["plan"]["blockers"]
    expect((result["code"], blocker["code"]) == ("plan-blocked", "incomplete"), blocker["message"])
    expect(not (root / "root/hook-finished").exists(), "the hook has not run to its end, and nothing says that it has")
    lab.pacman("-S", "scud-unrelated")
    expect(lab.scud("repair", "--dry-run")["code"] is None, "with the package back, nothing is left to do")
    lab.pacman("-R", "scud-unrelated")
    expect((root / "root/hook-finished").exists() and settled_as_is(lab, left),
           "after another removal that came to its end, the repair finds nothing left and settles the operation")
    last.unlink()

    heading("Repair: pacman was killed in a hook before its first package")
    first = hook(root, "zz-first", "PreTransaction", "/root/last-hook")
    left = cut_off(lab, stop, "install", "scud-unrelated", "--plan", lab.plan("install", "scud-unrelated")["id"])
    expect((left["outcome"]["state"], left["outcome"]["changes"]) == ("needs-repair", []), "no package shows that it began")
    result = repair(lab)
    receipt = result["payload"]["receipt"]
    expect(result["status"] == "success" and actions(receipt["plan"]) == [("install", "scud-unrelated", None, "1-1", "explicit")],
           "a repair makes the installation that somebody had asked for")
    first.unlink()

    heading("Repair: pacman gives up by itself after its first hook")
    half = root / "root/half-hook"
    half.write_text("#!/bin/sh\ntouch /root/half-done\n")
    half.chmod(0o755)
    hook(root, "60-half", "PreTransaction", "/root/half-hook")
    refuses = hook(root, "70-refuses", "PreTransaction", "/usr/bin/false", "AbortOnFail")
    watched = Watched(lab)
    result = lab.approve("install", "scud-other")
    show(result)
    left = result["payload"]["receipt"]
    watched.untouched("no transaction was started")
    expect((root / "root/half-done").exists() and result["code"] == "needs-repair",
           "but a hook has done its work, so Scud does not say that nothing happened")
    refuses.unlink()
    result = repair(lab)
    expect(result["status"] == "success" and result["payload"]["receipt"]["repairs"] == [left["operationId"]]
           and "scud-other" in lab.installed(), "without the hook that refuses, a repair finishes it")


# It ends pacman once, at the moment that the test has written down. Scripts and hooks call it.
STOPS = """#!/bin/sh
[ "$(cat /root/stop 2> /dev/null)" = "$*" ] || exit 0
rm /root/stop
pkill -9 -x pacman
"""
FUNCTIONS = ("pre_install", "post_install", "pre_upgrade", "post_upgrade", "pre_remove", "post_remove")
FIRST, LAST = "before every package", "after every package"
CHANGED = {"scud-aa": ("2-1", "explicit"), "scud-heir": ("2-1", "explicit"), "scud-zz": ("2-1", "dependency")}
# Each change with the moments at which it is stopped, and the packages of a repair at the end.
MOMENTS = (
    (("update",), CHANGED,
     (FIRST, "scud-gone pre_remove", "scud-gone post_remove", "scud-aa pre_upgrade", "scud-aa post_upgrade",
      "scud-heir pre_install", "scud-heir post_install", "scud-zz post_upgrade", LAST)),
    (("install", "scud-app"), CHANGED | {"scud-app": ("1-1", "explicit"), "scud-dep": ("1-1", "dependency")},
     (FIRST, "scud-dep pre_install", "scud-dep post_install", "scud-app pre_install", "scud-app post_install", LAST)),
    # What pacman did not take away is installed again, so that it is whole.
    (("remove", "scud-cc"), CHANGED,
     (FIRST, "scud-cc pre_remove", "scud-cc post_remove", LAST)),
)


class Stopped(Mirror):
    """The packages of one update, one installation and two removals. `scud-heir` takes the place of `scud-gone`."""

    def __init__(self, root):
        Lab.__init__(self, root)
        program = root / "root/stops"
        program.write_text(STOPS)
        program.chmod(0o755)
        for name, when, moment in (("00-first", "PreTransaction", FIRST), ("zz-last", "PostTransaction", LAST)):
            path = hook(root, name, when, f"/root/stops {moment}")
            path.write_text(path.read_text().replace("Operation = Install", "Operation = Install\nOperation = Upgrade", 1))
        for name in ("scud-aa", "scud-gone", "scud-zz"):
            self.own(name, "1-1")
        self.sh("mkdir /srv/first; mv /srv/lab/scud-aa-* /srv/lab/scud-gone-* /srv/lab/scud-zz-* /srv/first")
        for name, fields in (("scud-cc", ()), ("scud-dd", ()), ("scud-dep", ()), ("scud-app", ("depend = scud-dep",))):
            self.own(name, "1-1", *fields)
        self.own("scud-aa", "2-1")
        self.own("scud-heir", "2-1", "replaces = scud-gone", "conflict = scud-gone", "depend = scud-aa>=2")
        self.own("scud-zz", "2-1", "depend = scud-heir")
        self.publish()
        self.refresh()

    def own(self, name, version, *fields):
        script = "".join(f"{one}() {{\n  /root/stops {name} {one}\n}}\n" for one in FUNCTIONS)
        self.package(name, version, *fields, script=script)

    def again(self, change):
        """The packages of before, with pacman alone."""
        self.sh("own=$(pacman -Qq | grep '^scud-' || true); [ -z \"$own\" ] || pacman -Rdd --noconfirm $own; pacman "
                + ("-U --noconfirm /srv/first/*.zst; pacman -D --asdeps scud-zz" if change == "update"
                   else "-S --noconfirm scud-heir scud-zz; pacman -D --asexplicit scud-aa; pacman -D --asdeps scud-zz")
                + "; pacman -S --noconfirm scud-cc scud-dd")

    def stop(self, moment, *words):
        """Has pacman end at this moment, and looks at what is left."""
        shown = self.scud(*words, "--dry-run")
        (self.root / "root/stop").write_text(moment)
        left = cut_off(self, BY_ITSELF, *words, "--plan", shown["payload"]["plan"]["id"])
        expect(not (self.root / "root/stop").exists() and left["outcome"]["state"] == "needs-repair",
               f"pacman was stopped {moment if moment in (FIRST, LAST) else 'in ' + moment}: {' '.join(words)}")
        return left["operationId"]

    def own_packages(self):
        return {name: found for name, found in self.installed().items() if name.startswith("scud-")}


def finished_with_pacman(lab, names, is_rotated):
    """Follows the advice of a repair that is blocked by removals."""
    result = lab.scud("repair")
    [blocker] = result["payload"]["plan"]["blockers"]
    expect((result["code"], blocker["code"]) == ("plan-blocked", "incomplete") and ", ".join(names) in blocker["message"],
           f"the removal stays open: {blocker['message']}")
    lab.pacman("-S", *names)
    if is_rotated:
        (lab.root / "var/log/pacman.log").unlink()
    plan = lab.scud("repair")["payload"]
    plan = plan.get("plan") or plan["receipt"]["plan"]
    done = lab.scud("repair", "--plan", plan["id"])
    expect(done["status"] == ("success" if is_rotated else "unchanged"),
           f"with the package back, a repair ends it{', also without the log of before' if is_rotated else ''}")
    lab.pacman("-R", *names)


def wherever(root):
    """Every kind of moment at which pacman can end, alone and beside a removal that ended in its last hook."""
    lab = Stopped(root)
    heading("Repair: wherever pacman was stopped")
    count = 0
    for words, whole, moments in MOMENTS:
        for index, moment in enumerate(moments):
            for other in (None, "after" if index % 2 else "before"):
                count += 1
                print(f"  -- {count}. {' '.join(words)}, {moment}, {f'{other} another removal' if other else 'alone'}", flush=True)
                lab.again(words[0])
                # Two operations are open, and a repair can finish one of them.
                second = [lab.stop(LAST, "remove", "scud-dd")] if other == "before" else []
                first = [lab.stop(moment, *words)]
                second += [lab.stop(LAST, "remove", "scud-dd")] if other == "after" else []
                expected = whole | {"scud-cc": ("1-1", "explicit")} | ({} if other else {"scud-dd": ("1-1", "explicit")})
                removed = ["scud-dd"] if other else []
                if (words[0], moment) == ("remove", LAST):
                    del expected["scud-cc"]
                    removed.insert(0, "scud-cc")
                else:
                    shown = lab.scud("repair", "--dry-run")["payload"]
                    expect((shown["repairs"], shown["plan"].get("leftOpen", [])) == (first, second),
                           "the plan names what it finishes and what stays open")
                    name, script = moment.split(" ", 1)
                    unsure = [one for one in shown["plan"].get("remarks", []) if one.startswith("`post_install` of ")]
                    if script == "post_install":
                        expect(len(unsure) == 1 and f"remove {name} after" in unsure[0], f"and the script that may be missing: {unsure}")
                    elif moment in (FIRST, LAST):
                        expect(unsure == [], "and no script is missing")
                    result = lab.scud("repair", "--plan", shown["plan"]["id"])
                    expect(result["status"] == "success" and result["payload"]["receipt"]["repairs"] == first, "it succeeds")
                expect(lab.own_packages() == expected, f"pacman has {', '.join(sorted(expected))}, each with its reason")
                complete(lab, list(expected))
                if removed:
                    finished_with_pacman(lab, removed, is_rotated=index % 4 > 1)
                expect("repairs" not in lab.scud("repair")["payload"]["receipt"], "no operation is open any more")


STEPS = (full_disk, lost_network, repaired, killed, nothing_left, wherever)
