"""Run Scud against pacman in the pinned Arch root and check every claim about it.

    sudo python3 -B tests/arch-root/run.py --scud BINARY --native-tests BINARY [--measure | --faults]

--measure also builds libalpm-probe and prints the comparison behind docs/decisions/scud-nat-001.md.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

import catalog
import faults
import lifecycle
import updates
from lifecycle import expect, heading
from arch_root import Refused, disposable, enter, fingerprint, installed_digest, load, prepare, writes

STATE = "root/.local/state/scud/inventory/native.json"
# pacman's curl library makes a socket when it starts, to see whether there is IPv6. A refresh has to connect.
TRACE = ("open,openat,openat2,creat,rename,renameat,renameat2,unlink,unlinkat,rmdir,mkdir,mkdirat,mknod,mknodat,"
         "link,linkat,symlink,symlinkat,truncate,ftruncate,chmod,fchmod,fchmodat,chown,fchown,fchownat,lchown,"
         "utimensat,setxattr,connect,sendto,sendmsg")


def show(root, *command):
    """Print what a command does, for the receipts."""
    done = enter(root, *command, check=False)
    print(f"$ {' '.join(command)}\n{done.stdout}{done.stderr}[exit {done.returncode}]\n", flush=True)
    return done


def package(root, name, version, *fields):
    """A package without programs or scripts, so that its installation changes nothing else."""
    build = root / "root/build"
    shutil.rmtree(build, ignore_errors=True)
    content = build / "usr/share" / name
    content.mkdir(parents=True)
    (content / "version").write_text(version)
    lines = [f"pkgname = {name}", f"pkgbase = {name}", f"pkgver = {version}", "pkgdesc = Scud test package",
             "arch = any", "size = 1", "builddate = 1", "packager = Scud tests", *fields]
    (build / ".PKGINFO").write_text("\n".join(lines) + "\n")
    path = f"/root/{name}-{version}-any.pkg.tar.zst"
    enter(root, "sh", "-c", f"cd /root/build && bsdtar --zstd -cf {path} .PKGINFO usr")
    return path


class Scud:
    def __init__(self, root):
        self.root = root

    def run(self, *arguments, locale="C"):
        done = enter(self.root, "env", f"LC_ALL={locale}", "/opt/scud", *arguments, "--json", check=False)
        result = json.loads(done.stdout)
        result["exit"] = done.returncode
        return result

    def list(self):
        result = self.run("list")
        expect(result["exit"] == 0 and result["payload"]["current"], "scud list succeeds")
        return result["payload"]


def queries(root):
    heading("Search, info and list agree with pacman")
    scud = Scud(root)
    before = fingerprint(root)
    found = scud.run("search", "jq")["payload"]["candidates"]
    native = [line.split()[:2] for line in enter(root, "pacman", "-Ss", "jq").stdout.splitlines()
              if not line.startswith(" ")]
    expect(sorted([f"{c['repository']}/{c['name']}", c["versionRaw"]] for c in found) == sorted(native),
           f"scud search jq reports pacman's {len(native)} matches with their repository and version")
    info = scud.run("info", "arch:extra/jq")
    print(json.dumps(info["payload"], indent=2))
    printed = enter(root, "pacman", "-Si", "extra/jq").stdout
    expect(f": {info['payload']['package']['versionRaw']}\n" in printed, "scud info jq has pacman's version")
    expect(all(index["publishedAt"].startswith("2026-12-1") for index in info["payload"]["indexes"]),
           "scud info reports the age of the package list")
    missing = scud.run("search", "no-such-package-anywhere")
    expect((missing["exit"], missing["payload"]["candidates"]) == (0, []), "no match is an empty success")
    missing = scud.run("info", "no-such-package")
    expect((missing["exit"], missing["diagnostics"][0]["code"]) == (2, "package-not-found"),
           "info on an absent package is rejected")
    refused = scud.run("search", "jq", "--scope", "user")
    expect(refused["diagnostics"][0]["code"] == "target-not-configured", "there is no user environment")

    packages = scud.list()["packages"]
    listing = "".join(f"{p['name']} {p['versionRaw']}\n" for p in packages)
    native = enter(root, "pacman", "-Q").stdout
    expect(sorted(listing.splitlines()) == sorted(native.splitlines()),
           f"scud list has the {len(packages)} packages and versions of pacman -Q")
    for reason, option in (("explicit", "-Qqe"), ("dependency", "-Qqd")):
        names = enter(root, "pacman", option).stdout.split()
        expect(sorted(p["name"] for p in packages if p["reason"] == reason) == sorted(names),
               f"{len(names)} packages are {reason}, as in pacman {option}")
    for command in (("search", "jq"), ("info", "extra/jq"), ("list",)):
        translated = [scud.run(*command, locale=locale)["payload"] for locale in ("C", "de_DE.UTF-8")]
        for payload in translated:
            payload.pop("observedAt", None)
        expect(translated[0] == translated[1], f"scud {command[0]} gives the same result in a German environment")
    expect("Beschreibung" in enter(root, "env", "LC_ALL=de_DE.UTF-8", "pacman", "-Si", "jq").stdout,
           "control: pacman itself translates in that environment")
    expect(fingerprint(root) == before, "every native file kept its contents and date")

    print(enter(root, "/opt/scud", "search", "oniguruma").stdout)
    print("\n".join(enter(root, "/opt/scud", "list").stdout.splitlines()[:4]))
    enter(root, "useradd", "--create-home", "tester")
    user = enter(root, "setpriv", "--reuid=tester", "--regid=tester", "--clear-groups", "env", "HOME=/home/tester",
                 "/opt/scud", "list", "--json")
    expect(json.loads(user.stdout)["payload"]["packages"] == packages, "an ordinary user gets the same list")


def side_effects(root):
    heading("No refresh, lock or native write, on package lists from 2020")
    scud = Scud(root)
    for name in ("core", "extra"):
        subprocess.run(["touch", "-d", "2020-01-01T00:00:00Z", root / f"var/lib/pacman/sync/{name}.db"], check=True)
    before = fingerprint(root)

    def traced(*command):
        enter(root, "strace", "-f", "-qq", "-e", f"trace={TRACE}", "-o", "/root/trace", *command, check=False)
        return writes((root / "root/trace").read_text())

    for command in (("search", "jq"), ("info", "extra/jq"), ("list",)):
        # Only `scud list` keeps a record, and only there.
        attempts = [call for call in traced("/opt/scud", *command)
                    if command != ("list",) or '"/root/.local' not in call]
        expect(attempts == [], f"scud {command[0]}: no attempt to write, lock or connect {attempts}")
        if command != ("list",):
            ages = {i["publishedAt"] for i in scud.run(*command)["payload"]["indexes"]}
            expect(ages == {"2020-01-01T00:00:00Z"}, f"scud {command[0]} reports lists of 2020-01-01")
    expect(fingerprint(root) == before, "the native files are the same as before")

    # The same checks do notice a refresh, although it fails without a network.
    attempts = traced("pacman", "-Sy")
    expect(any("db.lck" in call for call in attempts), "control: the trace shows the lock of pacman -Sy")
    expect(fingerprint(root) != before, "control: the fingerprint shows that pacman -Sy ran")


def drift(root):
    heading("External changes")
    scud = Scud(root)
    first = scud.list()
    expect(first["changes"] == [], "the first observation claims no change")

    def after(claim, *command):
        enter(root, *command)
        native = fingerprint(root)
        seen = scud.list()
        again = scud.list()
        expect(fingerprint(root) == native, f"{claim}: two reconciliations left the native files alone")
        expect((again["generation"], again["changes"], again["packages"])
               == (seen["generation"], seen["changes"], seen["packages"]), f"{claim}: the second one found nothing new")
        for change in seen["changes"]:
            print("  ", json.dumps(change))
        return seen

    seen = after("install", "pacman", "-U", "--noconfirm", package(root, "scud-sample", "1-1"))
    [change] = seen["changes"]
    expect((change["kind"], change["cause"], change["before"]) == ("added", "external", None),
           "a package that pacman installed is external drift")
    expect((change["after"]["name"], change["after"]["versionRaw"], change["after"]["reason"])
           == ("scud-sample", "1-1", "explicit"), "it has pacman's identity and reason")
    [row] = [p for p in seen["packages"] if p["name"] == "scud-sample"]
    expect(row["ownership"] == "unmanaged", "no request owns it, so Scud never cleans it up")
    seen = after("upgrade", "pacman", "-U", "--noconfirm", package(root, "scud-sample", "2-1"))
    [change] = seen["changes"]
    expect((change["kind"], change["before"]["versionRaw"], change["after"]["versionRaw"])
           == ("changed", "1-1", "2-1"), "an upgrade has both versions")
    seen = after("reason", "pacman", "-D", "--asdeps", "scud-sample")
    [change] = seen["changes"]
    expect((change["before"]["reason"], change["after"]["reason"]) == ("explicit", "dependency"),
           "a new reason is a change")
    seen = after("remove", "pacman", "-R", "--noconfirm", "scud-sample")
    [change] = seen["changes"]
    expect((change["kind"], change["after"]) == ("removed", None), "a removal has only the old identity")
    expect(seen["packages"] == first["packages"], "the packages are the first ones again")
    expect(seen["generation"] == first["generation"] + 4, "each change was one generation")

    heading("Unavailable database")
    record = (root / STATE).read_bytes()
    local = root / "var/lib/pacman/local"
    enter(root, "mv", "/var/lib/pacman/local", "/var/lib/pacman/away")
    stale = scud.run("list")
    expect((stale["exit"], stale["status"], stale["diagnostics"][0]["code"]) == (7, "failed", "backend-unavailable"),
           "scud list fails")
    expect(stale["payload"] == seen | {"current": False, "observedAt": stale["payload"]["observedAt"]},
           "it still shows the last generation, marked as not current")
    print("\n".join(enter(root, "/opt/scud", "list", check=False).stdout.splitlines()[:2]))
    expect((root / STATE).read_bytes() == record, "the record of the last observation is unchanged")

    def refused(claim):
        before = fingerprint(root)
        codes = {scud.run(*command)["diagnostics"][0]["code"]
                 for command in (("search", "jq"), ("info", "jq"), ("list",))}
        expect(codes == {"backend-unavailable"} and fingerprint(root) == before,
               f"{claim}: search, info and list fail and write nothing of pacman's")

    refused("no installed database")
    local.mkdir()
    refused("an empty installed database")
    local.rmdir()
    done = show(root, "pacman", "-Qi")
    expect(local.exists() and not done.stdout, "control: pacman alone creates an empty database and lists nothing")
    shutil.rmtree(local)
    enter(root, "mv", "/var/lib/pacman/away", "/var/lib/pacman/local")
    expect(scud.list()["generation"] == seen["generation"], "after a repair the list is current again")


def timed(root, *command):
    started = time.monotonic()
    done = enter(root, *command)
    print(f"{' '.join(command)}: {time.monotonic() - started:.2f} s, {len(done.stdout)} bytes", flush=True)


def measure(root, probe):
    heading("Entering the root costs")
    timed(root, "true")
    heading("The pacman command line")
    timed(root, "pacman", "-Qi")
    timed(root, "/opt/scud", "list", "--json")
    timed(root, "/opt/scud", "search", "jq", "--json")
    timed(root, "/opt/scud", "search", "lib", "--json")
    show(root, "pacman", "--version")
    for locale in ("C", "de_DE.UTF-8"):
        for query in (["-Ss", "^jq$"], ["-Si", "jq"], ["-Qi", "jq"], ["-Si", "absent"], ["-Ss", "no-such-package"],
                      ["-Qi", "absent"], ["-Q", "jq"], ["-Sl", "nowhere"]):
            show(root, "env", f"LC_ALL={locale}", "pacman", *query)
    form = "%r %n %v %a %s %h"
    show(root, "pacman", "-Sp", "--print-format", form, "tree")
    show(root, "pacman", "-Rsp", "--print-format", form, "jq")
    show(root, "sh", "-c", "touch /var/lib/pacman/db.lck; pacman -Q jq; pacman -Ss '^jq$'; "
         "pacman -S --noconfirm tree; echo exit $?; rm /var/lib/pacman/db.lck")

    # A repository whose package conflicts with an installed one.
    enter(root, "pacman", "-U", "--noconfirm", package(root, "scud-sample", "1-1"))
    rival = package(root, "scud-rival", "1-1", "conflict = scud-sample", "provides = scud-sample=1")
    enter(root, "sh", "-c", f"cd /root && repo-add -q lab.db.tar.gz {rival} "
          "&& cp lab.db.tar.gz /var/lib/pacman/sync/lab.db "
          "&& printf '[lab]\\nSigLevel = Never\\nServer = file:///root\\n' >> /etc/pacman.conf")
    show(root, "pacman", "-Sp", "--print-format", form, "scud-rival")
    for locale in ("C", "de_DE.UTF-8"):
        show(root, "env", f"LC_ALL={locale}", "pacman", "-S", "--noconfirm", "scud-rival")

    heading("The libalpm binding")
    enter(root, "pacman", "-S", "--noconfirm", "--needed", "rust", "gcc", "pkgconf", network=True)
    shutil.copytree(probe, root / "root/probe")
    enter(root, "cargo", "build", "--release", "--locked", "--manifest-path", "/root/probe/Cargo.toml",
          network=True, capture_output=False)
    binary = "/root/probe/target/release/libalpm-probe"
    before = fingerprint(root)
    show(root, binary, "core", "extra", "lab")
    after = fingerprint(root)
    changed = sorted(path for path in before | after if before.get(path) != after.get(path))
    print(f"native paths that differ afterwards: {changed}")
    show(root, "setpriv", "--reuid=65534", "--regid=65534", "--clear-groups", binary, "core", "extra", "lab")
    show(root, "ldd", binary)
    show(root, "cargo", "tree", "--offline", "--manifest-path", "/root/probe/Cargo.toml", "-e", "no-dev",
         "-f", "{p} {l}")
    print("The same program on a machine without that libalpm:")
    outside = subprocess.run([str(root) + binary], text=True, capture_output=True, check=False)
    print(f"{outside.stderr}[exit {outside.returncode}]\n")
    print("The last binding for libalpm 15 only, built against this one:")
    enter(root, "sh", "-c", "cp -r /root/probe /root/older && cd /root/older && rm Cargo.lock "
          "&& sed -i 's/=5.0.2/=4.0.3/' Cargo.toml && cargo fetch", network=True)
    older = enter(root, "cargo", "build", "--offline", "--manifest-path", "/root/older/Cargo.toml", check=False)
    print("\n".join(older.stderr.splitlines()[-12:]) + f"\n[exit {older.returncode}]")
    expect("does not support libalpm v16.0.1" in older.stderr, "a binding for another libalpm refuses to build")


def native_tests(root):
    heading("Adapter tests with the real pacman")
    enter(root, "/opt/native-tests", "--include-ignored", capture_output=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scud", type=Path, required=True)
    parser.add_argument("--native-tests", type=Path)
    parser.add_argument("--measure", action="store_true")
    parser.add_argument("--faults", action="store_true", help="only let changes fail, and repair them")
    args = parser.parse_args()
    if not args.faults and not args.native_tests:
        parser.error("--native-tests is needed")
    target = load()
    with tempfile.TemporaryDirectory(prefix="scud-arch-root-") as directory:
        work = Path(directory)
        root = prepare(target, work)
        (root / "opt").mkdir(exist_ok=True)
        shutil.copy2(args.scud, root / "opt/scud")
        if not args.faults:
            shutil.copy2(args.native_tests, root / "opt/native-tests")
        heading("Target")
        print(json.dumps(target, indent=2))
        print(enter(root, "/opt/scud", "--version").stdout)
        sealed = fingerprint(root)

        steps = faults.STEPS if args.faults else (native_tests, queries, side_effects, drift, *catalog.STEPS,
                                                  *lifecycle.STEPS, *updates.STEPS)
        for step in steps:
            with disposable(root, work) as copy:
                step(copy)
        if args.measure:
            with disposable(root, work) as copy:
                measure(copy, Path(__file__).with_name("libalpm-probe"))

        heading("Reset")
        expect(fingerprint(root) == sealed, "the sealed root is unchanged after every copy was discarded")
        expect(installed_digest(root) == target["installedSha256"], "its installed packages have the pinned digest")


if __name__ == "__main__":
    try:
        main()
    except Refused as error:
        raise SystemExit(f"refused: {error}") from None
    except subprocess.CalledProcessError as error:
        raise SystemExit(f"{error}\n{error.stdout or ''}{error.stderr or ''}") from None
