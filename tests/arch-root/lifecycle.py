"""Install and remove packages with Scud in throw-away copies of the pinned root.

A small repository signed by a key of this run holds the packages for the cases that Arch's own
repositories do not have on demand. Installing `jq` uses Arch's own signed packages.
"""
import json
import shutil
import subprocess
import time

from arch_root import enter, fingerprint

REPOSITORY = "srv/lab"
OPERATIONS = "var/lib/scud/operations"
WAIT = "touch /root/started\nwhile [ ! -e /root/go ]; do sleep 0.1; done\n"
SLOW = f"post_install() {{\n{WAIT}}}\n"
# It calls pacman, which finds its lock held, and puts a directory where scud-late has a file.
MEDDLING = "post_install() {\n  pacman -S --noconfirm scud-lib\n  mkdir -p /usr/share/scud-late/version/in-the-way\n}\n"
# Named so that it runs after every hook of Arch.
LAST_HOOK = """[Trigger]
Operation = Install
Type = Package
Target = scud-*
[Action]
When = PostTransaction
Exec = /root/last-hook
"""


def heading(text):
    print(f"\n## {text}", flush=True)


def expect(condition, claim):
    print(f"{'ok  ' if condition else 'FAIL'} {claim}", flush=True)
    if not condition:
        raise SystemExit(1)


class Lab:
    """One copy of the root with the signed repository `lab`."""

    def __init__(self, root):
        self.root = root
        self.repository = root / REPOSITORY
        self.repository.mkdir(parents=True)
        self.sh("export GNUPGHOME=/root/gnupg; mkdir -m 700 $GNUPGHOME;"
                "gpg -q --batch --passphrase '' --quick-gen-key 'Scud tests <tests@invalid>' ed25519 sign never;"
                "gpg --batch --export > /root/key;"
                "id=$(gpg --batch --list-keys --with-colons | awk -F: '/^fpr/ {print $10; exit}');"
                "pacman-key --add /root/key; pacman-key --lsign-key $id")
        with (root / "etc/pacman.conf").open("a") as config:
            # Without a SigLevel of its own it has Arch's: a trusted signature for every package.
            config.write("\n[lab]\nServer = file:///srv/lab\n")
        self.package("scud-lib", "1-1")
        self.package("scud-own", "1-1")
        self.package("scud-tool", "1-1", "depend = scud-lib", "depend = scud-own", "backup = etc/scud-tool.conf",
                     files={"etc/scud-tool.conf": "packaged\n"})
        self.package("scud-other", "1-1", "depend = scud-lib")
        self.package("scud-old", "1-1")
        self.package("scud-new", "1-1", "conflict = scud-old", "provides = scud-old=1", "replaces = scud-old",
                     "depend = scud-lib")
        self.package("scud-needs", "1-1", "depend = scud-virtual")
        self.package("scud-first", "1-1", "provides = scud-virtual")
        self.package("scud-second", "1-1", "provides = scud-virtual")
        self.package("scud-broken", "1-1", "depend = scud-nowhere")
        self.package("scud-rival", "1-1", "conflict = scud-tool")
        self.package("scud-torn", "1-1", "depend = scud-tool", "depend = scud-rival")
        self.package("scud-slow", "1-1", "depend = scud-lib", script=SLOW)
        self.package("scud-unrelated", "1-1")
        self.package("scud-names", "1-1", files={"usr/share/scud-names/Grüße, 世界": "UTF-8\n"})
        self.package("scud-meddling", "1-1", script=MEDDLING)
        self.package("scud-late", "1-1", "depend = scud-meddling")
        self.publish()

    def sh(self, script, **options):
        return enter(self.root, "sh", "-euc", script, **options)

    def package(self, name, version, *fields, files=(), script=None):
        build = self.root / "root/build"
        shutil.rmtree(build, ignore_errors=True)
        content = {f"usr/share/{name}/version": version} | dict(files)
        for path, text in content.items():
            (build / path).parent.mkdir(parents=True, exist_ok=True)
            (build / path).write_text(text)
        lines = [f"pkgname = {name}", f"pkgbase = {name}", f"pkgver = {version}", "pkgdesc = Scud test package",
                 "arch = any", "size = 1048576", "builddate = 1", "packager = Scud tests", *fields]
        (build / ".PKGINFO").write_text("\n".join(lines) + "\n")
        if script:
            (build / ".INSTALL").write_text(script)
        file = f"/{REPOSITORY}/{name}-{version}-any.pkg.tar.zst"
        self.sh(f"export LC_ALL=C.UTF-8; cd /root/build; bsdtar --zstd -cf {file} .PKGINFO $([ ! -e .INSTALL ] || echo .INSTALL) *;"
                f"GNUPGHOME=/root/gnupg gpg -q --batch --yes --detach-sign {file}")
        return file

    def publish(self):
        """Makes the repository's list and puts it in place, as a completed `pacman -Sy` would."""
        # pacman gives a list the date of the server in whole seconds.
        self.sh(f"cd /{REPOSITORY}; repo-add -q lab.db.tar.gz *.pkg.tar.zst; touch -d @$(date +%s) lab.db.tar.gz;"
                "cp -p lab.db.tar.gz /var/lib/pacman/sync/lab.db")

    def pacman(self, *arguments):
        return enter(self.root, "pacman", "--noconfirm", *arguments)

    def scud(self, *arguments, user=(), **options):
        """Runs Scud and returns its JSON result, with the exit code and the first diagnostic's code."""
        done = enter(self.root, *user, "/opt/scud", *arguments, "--json", check=False, **options)
        if done.stderr:
            print("".join(f"     {line}\n" for line in done.stderr.splitlines()), end="", flush=True)
        result = json.loads(done.stdout)
        result["exit"] = done.returncode
        result["code"] = next((d["code"] for d in result["diagnostics"]), None)
        return result

    def plan(self, change, package, **options):
        result = self.scud(change, package, "--dry-run", **options)
        expect(result["status"] == "success", f"{change} {package}: there is an applicable plan")
        return result["payload"]["plan"]

    def approve(self, change, package, *options, **more):
        """Previews a change and applies exactly that plan."""
        plan = self.plan(change, package, **more)
        return self.scud(change, package, "--plan", plan["id"], *options, **more)

    def installed(self):
        rows = {}
        for reason, option in (("explicit", "-Qe"), ("dependency", "-Qd")):
            for line in enter(self.root, "pacman", option, check=False).stdout.splitlines():
                name, version = line.split()
                rows[name] = (version, reason)
        return rows

    def log(self):
        return (self.root / "var/log/pacman.log").read_text()

    def services(self):
        return sorted(str(path) for path in (self.root / "etc/systemd").rglob("*"))


def actions(plan):
    return [(a["effect"], a["name"], a["beforeVersionRaw"], a["afterVersionRaw"], a["reason"])
            for a in plan["actions"]]


def previews(root):
    heading("Install: previews")
    lab = Lab(root)
    lab.pacman("-S", "scud-old")
    enter(root, "useradd", "--create-home", "tester")
    before, services, installed = fingerprint(root), lab.services(), lab.installed()
    plan = lab.plan("install", "scud-tool")
    print(json.dumps(plan, indent=2))
    expect(actions(plan) == [("install", "scud-lib", None, "1-1", "dependency"),
                             ("install", "scud-own", None, "1-1", "dependency"),
                             ("install", "scud-tool", None, "1-1", "explicit")],
           "the plan has the requested package and its dependencies")
    printed = enter(root, "pacman", "-Sp", "--print-format", "%n %v %f %h", "lab/scud-tool").stdout.splitlines()
    expect([f"{a['name']} {a['afterVersionRaw']} {a['artifact']['fileName']} {a['artifact']['sha256']}"
            for a in plan["actions"]] == printed, "they are the files that pacman itself would use, in its order")
    expect(plan["trust"][0]["signatureRequired"] and plan["requiresRoot"], "it names the signature check and root")
    expect(plan["impact"]["services"] is None and plan["impact"]["restartRequired"] is None,
           "effects on services and restarts are unknown, not none")
    expect(plan["impact"]["installedChangeRaw"] == "+3.00 MiB", "the installed size is pacman's sum")
    expect(lab.plan("install", "scud-tool") == plan, "a second preview is the same in every field")
    tester = ("setpriv", "--reuid=tester", "--regid=tester", "--clear-groups", "env", "HOME=/home/tester")
    expect(lab.plan("install", "scud-tool", user=tester) == plan, "an ordinary user gets the same plan")

    plan = lab.plan("install", "scud-new")
    expect(actions(plan)[-1] == ("remove", "scud-old", "1-1", None, "explicit")
           and plan["actions"][-1]["cause"] == {"kind": "replaced-by", "name": "scud-new"},
           "a replacement names the package that goes and why")
    for name, blocker, text in (("scud-needs", "provider-choice", "2 providers available for scud-virtual"),
                                ("scud-broken", "unsatisfied-dependency", "'scud-nowhere' required by scud-broken"),
                                ("scud-torn", "conflict", "scud-rival-1-1 and scud-tool-1-1 are in conflict")):
        result = lab.scud("install", name)
        plan = result["payload"]["plan"]
        expect((result["exit"], result["code"], plan["actions"]) == (2, "plan-blocked", [])
               and plan["blockers"][0]["code"] == blocker and text in plan["blockers"][0]["message"],
               f"{name}: {plan['blockers'][0]['message']}")
        refused = lab.scud("install", name, "--plan", plan["id"])
        expect(refused["code"] == "plan-blocked", f"{name}: its ID approves nothing")
    result = lab.scud("install", "scud-old")
    expect((result["exit"], result["status"]) == (3, "unchanged"), "an installed package needs no change")

    denied = lab.scud("install", "scud-tool", "--plan", lab.plan("install", "scud-tool")["id"], user=tester)
    expect((denied["exit"], denied["code"]) == (4, "permission-denied"), "an ordinary user cannot apply a plan")
    expect(fingerprint(root) == before, "no preview or refusal changed a native file, the lock and log included")
    expect((lab.services(), lab.installed()) == (services, installed), "no service or package changed")
    expect(not (root / "var/lib/scud").exists(), "no preview recorded an operation")
    shown = enter(root, "/opt/scud", "install", "scud-new", check=False)
    print(shown.stdout)
    expect(shown.returncode == 2 and "Plan: " in shown.stdout and "error[not-approved]" in shown.stderr,
           "without a terminal, a plan ID or --dry-run the plan is shown and the command fails")


def refusals(root):
    heading("Install: stale plans, partial upgrades and unverified files")
    lab = Lab(root)

    def refused(claim, code, exit_code, plan=None):
        before, log = lab.installed(), lab.log()
        plan = plan or lab.plan("install", "scud-tool")["id"]
        result = lab.scud("install", "scud-tool", "--plan", plan)
        expect((result["code"], result["exit"]) == (code, exit_code),
               f"{claim}: {result['diagnostics'][0]['message']}")
        expect(lab.installed() == before and "transaction started" not in lab.log()[len(log):],
               f"{claim}: nothing was installed and pacman started no transaction")
        return result

    old = lab.plan("install", "scud-tool")["id"]
    lab.pacman("-S", "scud-unrelated")
    result = refused("another package was installed", "stale-plan", 2, old)
    expect("the installed packages changed" in result["diagnostics"][0]["message"], "it names the installed packages")
    old = lab.plan("install", "scud-tool")["id"]
    lab.package("scud-later", "1-1")
    lab.publish()
    result = refused("the package list was replaced", "stale-plan", 2, old)
    expect("the package lists changed" in result["diagnostics"][0]["message"], "it names the package lists")
    expect(lab.scud("history")["payload"]["operations"] == [], "a refused plan is no operation")

    # A list that is newer than the system, as after `pacman -Sy` alone.
    lab.package("scud-unrelated", "2-1")
    lab.publish()
    native = fingerprint(root)
    for name in ("scud-tool", "scud-unrelated"):
        result = lab.scud("install", name)
        plan = result["payload"]["plan"]
        expect((result["code"], plan["blockers"][0]["code"]) == ("plan-blocked", "partial-upgrade"),
               f"{name}: {plan['blockers'][0]['message']}")
    expect(fingerprint(root) == native, "no list was refreshed and no package changed")
    lab.pacman("-Su")

    file = lab.repository / "scud-lib-1-1-any.pkg.tar.zst"
    good, signature = file.read_bytes(), file.with_name(file.name + ".sig")
    kept = signature.read_bytes()
    file.write_bytes(good[:-1] + bytes([good[-1] ^ 1]))
    refused("a file has other contents", "verification-failed", 5)
    file.write_bytes(good)
    signature.unlink()
    refused("a file has no signature", "unknown-backend-state", 7)
    signature.write_bytes((lab.repository / "scud-own-1-1-any.pkg.tar.zst.sig").read_bytes())
    refused("a file has the signature of another one", "verification-failed", 5)
    signature.write_bytes(kept)

    # What a power cut can leave: a complete name without the complete contents. The mirror still has the file.
    for size, left in ((0, "nothing"), (100, "a part")):
        lab.pacman("-Sw", "scud-own")
        [cached] = (root / "var/cache/pacman/pkg").glob("scud-own-1-1-*.zst")
        whole = cached.read_bytes()
        cached.write_bytes(whole[:size])
        result = lab.approve("install", "scud-own")
        expect(result["status"] == "success" and cached.read_bytes() == whole,
               f"a file in the cache with {left} of its contents is downloaded again")
        lab.pacman("-R", "scud-own")
    config = root / "etc/pacman.conf"
    strict = config.read_text()
    config.write_text(strict.replace("[lab]\n", "[lab]\nSigLevel = Never\n"))
    result = lab.scud("install", "scud-tool")
    expect(result["payload"]["plan"]["blockers"][0]["code"] == "unsigned-source",
           "a repository without required signatures blocks the plan")
    config.write_text(strict)
    expect(lab.approve("install", "scud-tool")["status"] == "success", "with everything restored the same plan works")


def installs(root):
    heading("Install: lock, change and receipt")
    lab = Lab(root)
    lab.pacman("-S", "scud-old")
    lab.scud("list")
    lock = root / "var/lib/pacman/db.lck"
    plan = lab.plan("install", "scud-tool")["id"]
    # A real pacman that holds its lock while it waits for an answer.
    holder = subprocess.Popen(["unshare", "--mount", "chroot", root, "/usr/bin/env", "-i", "PATH=/usr/bin", "LC_ALL=C",
                               "pacman", "-S", "scud-unrelated"], stdin=subprocess.PIPE, text=True,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    while not lock.exists():
        time.sleep(0.05)
    held = (lock.stat().st_ino, lock.stat().st_mtime_ns)
    started = time.monotonic()
    busy = lab.scud("install", "scud-tool", "--plan", plan, "--wait", "2")
    expect((busy["exit"], busy["code"]) == (7, "backend-busy") and 2 <= time.monotonic() - started < 20,
           f"while pacman holds its lock, Scud waits two seconds: {busy['diagnostics'][0]['message']}")
    expect(holder.poll() is None and (lock.stat().st_ino, lock.stat().st_mtime_ns) == held,
           "the holder still runs and its lock is untouched")
    holder.communicate("n\n")
    expect(not lock.exists(), "pacman released its own lock")

    log = lab.log()
    result = lab.scud("install", "scud-tool", "--plan", plan)
    print(json.dumps(result["payload"]["receipt"] | {"plan": "as above"}, indent=2))
    receipt = result["payload"]["receipt"]
    expect((result["exit"], receipt["outcome"]["state"]) == (0, "succeeded"), "the same plan is applied after that")
    rows = {name: row for name, row in lab.installed().items() if name.startswith("scud-")}
    expect(rows == {"scud-old": ("1-1", "explicit"), "scud-tool": ("1-1", "explicit"),
                    "scud-lib": ("1-1", "dependency"), "scud-own": ("1-1", "dependency")},
           "pacman records the requested package as explicit and the others as dependencies")
    expect({c["after"]["name"] for c in receipt["outcome"]["changes"]} == {"scud-tool", "scud-lib", "scud-own"},
           "the receipt has every observed change")
    new = lab.log()[len(log):]
    expect(new.count(f"scud-{receipt['operationId']}-") == 1 and new.count("transaction completed") == 1,
           "pacman's log names the operation, and one transaction completed")
    expect(all(e["signature"] == "trusted" for e in receipt["evidence"]) and len(receipt["evidence"]) == 3,
           "each file has evidence")
    expect(not lock.exists(), "no lock is left")
    changes = lab.scud("list")["payload"]["changes"]
    expect({c["cause"] for c in changes} == {"operation"} and len(changes) == 3,
           "scud list knows its own changes from external ones")

    native = fingerprint(root)
    again = lab.scud("install", "scud-tool", "--plan", plan)
    expect((again["exit"], again["payload"]["receipt"]["outcome"]["state"]) == (3, "unchanged")
           and fingerprint(root) == native, "asking again changes nothing and says so")
    result = lab.approve("install", "scud-new")
    expect(result["status"] == "success" and "scud-old" not in lab.installed(), "a replacement removes the old package")
    print(enter(root, "/opt/scud", "history").stdout)


def failures(root):
    heading("Install: file names and a failed transaction")
    lab = Lab(root)
    plain = enter(root, "pacman", "-S", "--noconfirm", "scud-names", check=False)
    expect(plain.returncode != 0 and "scud-names" not in lab.installed(),
           "control: in the plain C locale pacman cannot unpack a file name that is not ASCII")
    expect(lab.approve("install", "scud-names")["status"] == "success"
           and (root / "usr/share/scud-names/Grüße, 世界").read_text() == "UTF-8\n", "Scud installs that package")

    log = lab.log()
    result = lab.approve("install", "scud-late")
    receipt = result["payload"]["receipt"]
    print(json.dumps({k: receipt[k] for k in ("completion", "outcome")}, indent=2))
    expect("(unable to lock database)" in lab.log()[len(log):] and "transaction failed" in lab.log()[len(log):],
           "a script called pacman, which found its own lock held, and the transaction failed later")
    expect((result["exit"], result["code"], receipt["outcome"]["state"]) == (6, "needs-repair", "needs-repair"),
           "that is not taken for a lock that kept pacman from starting")
    expect({c["after"]["name"] for c in receipt["outcome"]["changes"]}
           == {name for name in lab.installed() if name in ("scud-late", "scud-meddling")} != set(),
           "the receipt has what the failed transaction changed")
    expect(lab.log()[len(log):].count(f"scud-{receipt['operationId']}-") == 1, "pacman was started once")


def interruptions(root):
    heading("Install: interruptions")
    lab = Lab(root)
    plan = lab.plan("install", "scud-slow")["id"]
    # Everything runs in one namespace, so that pacman can outlive Scud. The signal goes to the whole
    # process group, as from Ctrl-C at a terminal.
    script = f"""
        setsid env --default-signal=INT /opt/scud install scud-slow --plan {plan} --json > /root/first & scud=$!
        while [ ! -e /root/started ]; do sleep 0.05; done
        kill -INT -$scud; wait $scud && exit 1
        /opt/scud history --json > /root/open
        touch /root/go
        while [ -e /var/lib/pacman/db.lck ]; do sleep 0.05; done
        /opt/scud install scud-other --json --dry-run > /root/preview
        plan=$(jq -r .payload.plan.id /root/preview)
        /opt/scud install scud-other --plan $plan --json > /root/next || true
        /opt/scud reconcile --json > /root/reconciled || true
    """
    lab.sh(script)

    def read(name):
        return json.loads((root / "root" / name).read_text())

    [receipt] = read("open")["payload"]["operations"]
    expect((receipt["completion"], receipt["outcome"]) == (None, None) and receipt["approval"]["plan"] == plan,
           "Scud was interrupted during the change: its record names the plan and no result")
    expect(f"scud-{receipt['operationId']}-" in lab.log(), "pacman's log has the ID of that record")
    expect(read("next")["diagnostics"][0]["code"] == "operation-unresolved" and "scud-other" not in lab.installed(),
           "nothing else starts before somebody has looked")
    [receipt] = read("reconciled")["payload"]["operations"]
    print(json.dumps(receipt["outcome"], indent=2))
    expect("scud-slow" in lab.installed() and "transaction completed" in lab.log(),
           "the same interrupt did not reach pacman, which finished on its own")
    [problem] = receipt["outcome"]["problems"]
    expect(receipt["outcome"]["state"] == "needs-repair" and "last hooks may not have finished" in problem,
           "reconciling finds every package and still claims no success, because the log cannot show the last hooks")

    lab.pacman("-R", "scud-slow")
    lab.sh("rm /root/started /root/go")
    plan = lab.plan("install", "scud-slow")["id"]
    lab.sh(f"""
        /opt/scud install scud-slow --plan {plan} --json > /root/first & scud=$!
        while [ ! -e /root/started ]; do sleep 0.05; done
        pkill -9 -x pacman; touch /root/go
        wait $scud || true
        /opt/scud reconcile --json > /root/reconciled || true
    """)
    first = read("first")
    lock = root / "var/lib/pacman/db.lck"
    expect((first["diagnostics"][0]["code"], first["payload"]["receipt"]["outcome"]) == ("operation-unresolved", None),
           "pacman was killed during the change: the result is unknown, not a failure or a success")
    expect(read("reconciled")["diagnostics"][0]["code"] == "backend-busy" and lock.exists(),
           "pacman's lock is still there, and Scud does not remove it")
    lock.unlink()
    result = lab.scud("reconcile")
    [receipt] = result["payload"]["operations"]
    print(json.dumps(receipt["outcome"], indent=2))
    expect((result["exit"], receipt["outcome"]["state"]) == (6, "needs-repair") and "scud-slow" in lab.installed(),
           "after the administrator removed it: the package is there, but its script did not finish")

    # The same during a hook that runs after pacman has logged the end of the transaction.
    (root / "etc/pacman.d/hooks").mkdir(exist_ok=True)
    (root / "etc/pacman.d/hooks/zz-last.hook").write_text(LAST_HOOK)
    hook = root / "root/last-hook"
    hook.write_text(f"#!/bin/sh\n{WAIT}touch /root/hook-finished\n")
    hook.chmod(0o755)
    lab.sh("rm /root/started /root/go")
    log = lab.log()
    plan = lab.plan("install", "scud-other")["id"]
    lab.sh(f"""
        /opt/scud install scud-other --plan {plan} --json > /root/first & scud=$!
        while [ ! -e /root/started ]; do sleep 0.05; done
        kill -9 $scud; pkill -9 -x pacman; pkill -9 last-hook
        wait $scud || true
        rm /var/lib/pacman/db.lck
        /opt/scud reconcile --json > /root/reconciled || true
    """)
    [receipt] = read("reconciled")["payload"]["operations"]
    print(json.dumps(receipt["outcome"], indent=2))
    expect("transaction completed" in lab.log()[len(log):] and not (root / "root/hook-finished").exists(),
           "Scud and pacman were killed in the last hook, after pacman had logged the end of the transaction")
    expect(receipt["outcome"]["state"] == "needs-repair" and "zz-last.hook" in receipt["outcome"]["problems"][0],
           f"that is no success, and the hook is named: {receipt['outcome']['problems'][0]}")


def removals(root):
    heading("Remove")
    lab = Lab(root)
    lab.pacman("-S", "scud-tool", "scud-other")
    enter(root, "useradd", "--create-home", "tester")
    marker = root / "home/tester/scud-tool.conf"
    marker.write_text("mine\n")
    native = fingerprint(root)
    result = lab.scud("remove", "scud-lib")
    messages = " ".join(b["message"] for b in result["payload"]["plan"]["blockers"])
    expect(result["code"] == "plan-blocked" and "scud-tool" in messages and "scud-other" in messages,
           f"a library with two users stays: {messages}")
    config = root / "etc/pacman.conf"
    plain = config.read_text()
    config.write_text(plain.replace("[options]\n", "[options]\nHoldPkg = scud-other\n", 1))
    result = lab.scud("remove", "scud-other")
    expect(result["payload"]["plan"]["blockers"][0]["code"] == "protected", "a protected package stays")
    config.write_text(plain)
    subprocess.run(["touch", "-d", f"@{native['etc/pacman.conf'][0] / 1e9:.9f}", config], check=True)
    (root / "etc/scud-tool.conf").write_text("changed\n")

    plan = lab.plan("remove", "scud-tool")
    expect(actions(plan) == [("remove", "scud-tool", "1-1", None, "explicit")], "only the named package is in the plan")
    expect(plan["leftovers"] == {"unneeded": ["scud-own"], "keptConfiguration": ["/etc/scud-tool.conf"]},
           f"what stays is listed apart: {plan['leftovers']}")
    expect({k: v for k, v in fingerprint(root).items() if k != "etc/pacman.conf"}
           == {k: v for k, v in native.items() if k != "etc/pacman.conf"}, "previews changed no native file")
    lab.pacman("-D", "--asexplicit", "scud-own")
    before = lab.installed()
    result = lab.scud("remove", "scud-tool", "--plan", plan["id"])
    expect(result["code"] == "stale-plan" and lab.installed() == before,
           f"scud-own became explicit: {result['diagnostics'][0]['message']}")
    lab.pacman("-D", "--asdeps", "scud-own")

    result = lab.approve("remove", "scud-tool")
    expect(result["status"] == "success", "a new plan is applied")
    after = lab.installed()
    del before["scud-tool"]
    before["scud-own"] = ("1-1", "dependency")
    expect(after == before, "nothing but the named package is gone, neither its dependencies nor anything else")
    expect((root / "etc/scud-tool.conf.pacsave").read_text() == "changed\n", "pacman kept the changed configuration")
    native = fingerprint(root)
    again = lab.scud("remove", "scud-tool", "--plan", plan["id"])
    receipt = again["payload"]["receipt"]
    expect((again["exit"], receipt["outcome"]["state"], receipt["completion"]) == (3, "unchanged", None)
           and receipt["operationId"], "removing it again has its own receipt without a change")
    expect(fingerprint(root) == native and marker.read_text() == "mine\n",
           "no native file and no file of the user changed")


def official(root):
    heading("Arch's own jq")
    lab = Lab(root)
    before = lab.installed()
    # The sealed root has jq already, so it goes first.
    expect(lab.approve("remove", "jq")["status"] == "success", "scud remove jq")
    expect(lab.approve("remove", "oniguruma")["status"] == "success", "scud remove oniguruma")
    shown = enter(root, "/opt/scud", "install", "jq", "--dry-run", network=True)
    print(shown.stdout)
    result = lab.approve("install", "jq", network=True)
    receipt = result["payload"]["receipt"]
    print(json.dumps(receipt["evidence"], indent=2))
    expect(result["status"] == "success" and {e["signature"] for e in receipt["evidence"]} == {"trusted"},
           "scud install jq installs two packages with signatures by Arch's keys")
    expect(lab.installed() == before, "the packages, versions and reasons are the ones that the root started with")
    expect(enter(root, "sh", "-c", "echo '[1,2]' | jq -c 'map(.+1)'").stdout == "[2,3]\n", "jq works")


STEPS = (previews, refusals, installs, failures, interruptions, removals, official)
