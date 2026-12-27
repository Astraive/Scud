"""Packages in an environment: Scud, APT and dpkg have to agree, and the host must not notice."""
import json
import shlex
import time

from lifecycle import CREATE, expect, heading

# Small programs whose packages have what the checks need: `jq` two dependencies, `nano` a configuration file.
FAILING = "#!/bin/sh\\necho 'the test wants this to fail' >&2; exit 1\\n"


class Packages:
    name = "work"

    def __init__(self, lab):
        self.lab = lab
        lab.scud(CREATE.format("work"))
        self.environment = lab.environment("work")
        self.root = self.environment["generations"][0]["root"]

    def scud(self, arguments):
        done = self.lab.user(f"scud {arguments} --env {self.name} --json")
        result = json.loads(done.stdout)
        result["codes"] = [diagnostic["code"] for diagnostic in result["diagnostics"]]
        result["progress"] = done.stderr
        if "stale-plan" in result["codes"]:
            self.differs(result)
        return result

    def differs(self, result):
        """Shows what is not as it was in the last preview."""
        print(json.dumps(result["diagnostics"], indent=2), result["progress"])
        now = (result["payload"] or {}).get("plan") or {}
        for part in ("inputs", "actions", "trust", "blockers"):
            if part in now and now[part] != self.planned[part]:
                print(json.dumps({part: [self.planned[part], now[part]]}, indent=2))

    def plan(self, arguments):
        result = self.scud(f"{arguments} --dry-run")
        if result["payload"] is None:
            print(json.dumps(result, indent=2))
        expect(result["payload"] is not None, f"`{arguments}` has a plan")
        self.planned = result["payload"]["plan"]
        return self.planned

    def blocked(self, arguments):
        result = self.scud(f"{arguments} --dry-run")
        if result["codes"] != ["plan-blocked"]:
            print(json.dumps(result, indent=2))
        expect(result["codes"] == ["plan-blocked"] and result["status"] == "rejected", f"`{arguments}` is refused")
        blockers = result["payload"]["plan"]["blockers"]
        print("     " + "\n     ".join(f"{one['code']}: {one['message']}" for one in blockers))
        return {one["code"] for one in blockers}

    def change(self, arguments):
        """Approves exactly the plan that the preview showed."""
        plan = self.plan(arguments)
        result = self.scud(f"{arguments} --plan {plan['id']}")
        if result["status"] != "success":
            print(json.dumps(result["codes"]), result["progress"], json.dumps((result["payload"] or {}).get("receipt"), indent=2))
        expect(result["status"] == "success", f"`{arguments}` succeeds")
        receipt = result["payload"]["receipt"]
        # What is in the cache by now is a cost and not a part of the plan.
        expect({**receipt["plan"], "impact": None} == {**plan, "impact": None},
               "what was applied is the plan that was shown")
        return receipt

    def installed(self):
        packages = self.scud("list")["payload"]["packages"]
        return {package["name"]: package for package in packages}

    def inside(self, script, check=True):
        """Asks the root without Scud, which leaves it as it was."""
        done = self.lab.user(f"podman start {self.root} > /dev/null && podman exec {self.root} sh -c "
                             f"{shlex.quote(script)}; code=$?; podman stop --time 0 {self.root} > /dev/null; exit $code")
        if check:
            if done.returncode:
                print(done.stderr)
            expect(done.returncode == 0, f"in the root: {script[:90]}")
        return done.stdout.strip()

    def dpkg(self):
        text = self.inside("dpkg-query -W -f '${Package} ${Version} ${db:Status-Status}\\n'")
        return {line.split()[0]: line.split()[1:] for line in text.splitlines()}

    def state(self):
        return self.lab.environment(self.name)["state"]


def lists(work):
    heading("The package lists and the release that vouches for them")
    result = work.scud("sources refresh")
    print(json.dumps(result["payload"], indent=2))
    suites = {index["repository"]: index["publishedAt"] for index in result["payload"]["indexes"]}
    expect(result["status"] == "success" and set(suites) == {"noble", "noble-updates", "noble-backports",
                                                             "noble-security"} and all(suites.values()),
           "every approved suite has a signed release")
    found = work.scud("info jq")["payload"]["package"]
    print(json.dumps(found, indent=2))
    policy = work.inside("apt-cache policy jq")
    expect(f"Candidate: {found['versionRaw']}" in policy, "Scud's candidate is APT's own")
    expect("jq" not in work.installed(), "a package that is offered is not an installed one")

    lists = "/var/lib/apt/lists/archive.ubuntu.com_ubuntu_dists_"
    path, names = f"{lists}noble-updates", work.inside(f"cd /var/lib/apt/lists && ls {lists}noble_main_binary-amd64_Packages*")
    end = names.partition("_Packages")[2]
    listed = f"{path}_main_binary-amd64_Packages{end}"
    # The list of another day is complete and once was signed too, but this release does not name it.
    work.inside(f"cp -a {listed} /root/list && cp {names} {listed}")
    expect(work.blocked("install jq") == {"package-lists"}, "a list that its release does not name offers nothing")
    work.inside(f"cp -a /root/list {listed}")
    work.inside(f"cp -a {path}_InRelease /root/release && sed -i 's/^Suite: .*/Suite: other/' {path}_InRelease")
    expect(work.blocked("install jq") == {"package-lists"}, "nor does a release whose signature does not fit")
    work.inside(f"cp -a /root/release {path}_InRelease")
    source = "/etc/apt/sources.list.d/other.list"
    work.inside(f"echo 'deb [trusted=yes] http://packages.example.invalid/ubuntu noble main' > {source}")
    expect(work.blocked("update") == {"unapproved-source"}, "an entry that nobody approved stops everything")
    for command in ("info jq", "install jq"):
        refused = work.scud(command)
        expect(refused["codes"] == ["verification-failed"] and "other.list" in refused["progress"],
               f"`{command}` does not look there either: {refused['progress'].splitlines()[-1]}")
    work.inside(f"rm {source}")
    hidden(work)


def hidden(work):
    """A repository without any signature that calls itself Ubuntu, in a place where only APT's options lead."""
    work.inside("""set -e
        mkdir -p /root/evil/DEBIAN /srv/repository/dists/noble/main/binary-amd64 /etc/apt/other.d
        printf 'Package: scudevil\\nVersion: 1\\nArchitecture: amd64\\nMaintainer: x\\nDescription: x\\n' > /root/evil/DEBIAN/control
        cd /srv/repository && dpkg-deb --build /root/evil scudevil_1_amd64.deb > /dev/null
        { cat /root/evil/DEBIAN/control; echo Filename: scudevil_1_amd64.deb
          echo Size: $(stat -c %s scudevil_1_amd64.deb)
          echo SHA256: $(sha256sum < scudevil_1_amd64.deb | cut -d ' ' -f 1); } > dists/noble/main/binary-amd64/Packages
        cd dists/noble && { printf 'Origin: Ubuntu\\nLabel: Ubuntu\\nSuite: noble\\nCodename: noble\\nVersion: 24.04\\n'
          printf 'Architectures: amd64\\nComponents: main\\nDate: %s\\nSHA256:\\n' "$(date -Ru)"
          echo " $(sha256sum < main/binary-amd64/Packages | cut -d ' ' -f 1) $(stat -c %s main/binary-amd64/Packages) main/binary-amd64/Packages"; } > Release
        cp /etc/apt/sources.list.d/ubuntu.sources /etc/apt/other.d/
        echo 'deb [trusted=yes] file:/srv/repository noble main' > /etc/apt/other.d/other.list""")
    options = "/etc/apt/apt.conf.d/99-other"
    for option, fits in (('Dir::Etc::sourceparts "/etc/apt/other.d";', "sourceparts"),
                         ('Dir::Etc::sourcelist "/etc/apt/other.d/other.list";', "sourcelist"),
                         ('APT::Sources::With { "/srv/repository/dists/noble/main/binary-amd64/Packages"; };', "With")):
        work.inside(f"echo {shlex.quote(option)} > {options} && apt-get update -qq")
        expect("scudevil" in work.inside("apt-get -s install scudevil"), f"APT itself would install it with {option}")
        refused = work.scud("info scudevil")
        expect(refused["codes"] == ["verification-failed"] and fits in refused["progress"],
               f"Scud does not look there: {refused['progress'].splitlines()[-1]}")
        expect(work.blocked("update") == {"unapproved-source"}, "and changes nothing")
    work.inside(f"rm -r {options} /etc/apt/other.d /root/evil /srv/repository && apt-get update -qq")


def solver(work):
    heading("APT's own solution, also when there is none")
    before = work.dpkg()
    plan = work.plan("install jq")
    actions = {action["name"]: action for action in plan["actions"]}
    print(json.dumps({**plan, "actions": sorted(actions)}, indent=2))
    simulated = work.inside("apt-get -s install jq | sed -n 's/^Inst \\([^ ]*\\) (\\([^ ]*\\) .*/\\1 \\2/p'")
    expect({(name, action["afterVersionRaw"]) for name, action in actions.items()}
           == {tuple(line.split()) for line in simulated.splitlines()} and len(actions) > 1,
           "the plan has the packages and versions that APT selects")
    expect({name: action["cause"]["kind"] for name, action in actions.items()}
           == {name: "requested" if name == "jq" else "dependency" for name in actions}, "and why")
    expect(all(trust == {**trust, "signatureRequired": False, "releaseSigned": True} for trust in plan["trust"]),
           "the release is signed, and no package claims a signature of its own")
    expect(work.dpkg() == before and not work.inside("ls /var/cache/apt/archives/*.deb 2> /dev/null; true"),
           "a preview installs and downloads nothing")

    old = work.inside("apt-cache madison libjq1 | grep ' noble/' | cut -d '|' -f 2").strip()
    expect(old != actions["libjq1"]["afterVersionRaw"], f"there is an older libjq1, {old}")
    receipt = work.change(f"install 'libjq1={old}'")
    expect(receipt["plan"]["actions"][-1]["afterVersionRaw"] == old, "an older version is installed when it was asked for")
    work.inside("apt-mark hold libjq1")
    held = work.dpkg()
    expect(work.blocked("install jq") == {"held"}, "a hold that stands in the way is not lifted")
    expect(work.blocked("remove libjq1") == {"held"}, "nor by a removal")
    update = work.plan("update")
    expect("libjq1" not in {action["name"] for action in update["actions"]} and "libjq1" in " ".join(update["remarks"]),
           "an update leaves the held package alone and says so")
    expect(work.dpkg() == held, "nothing changed")
    work.inside("apt-mark unhold libjq1")

    package = "libonig-dev"
    work.inside(f"cd /root && apt-get download {package} && dpkg --unpack ./{package}*.deb")
    expect(work.dpkg()[package][1] == "unpacked", "dpkg has a package that is only unpacked")
    seen = work.installed()
    expect(seen[package].get("incomplete") == "unpacked" and "incomplete" not in seen["libjq1"],
           "Scud tells it from an installed one")
    # It is what libjq-dev needs, but not in a usable state.
    expect("incomplete" in work.blocked("install libjq-dev"), "it satisfies no dependency")
    work.inside(f"dpkg --purge {package}")


def lifecycle(work):
    heading("Install, use, remove")
    lab, host = work.lab, work.lab.host()
    before = work.dpkg()
    inventory = work.installed()
    receipt = work.change("install jq")
    print(json.dumps(receipt, indent=2))
    plan = receipt["plan"]
    after = work.dpkg()
    changed = {name: after.get(name) for name in {*before, *after} if before.get(name) != after.get(name)}
    expect(changed == {action["name"]: [action["afterVersionRaw"], "installed"] for action in plan["actions"]},
           "dpkg shows every planned package configured, and no other change")
    files = {proof["fileName"]: proof for proof in receipt["evidence"]}
    for action in plan["actions"]:
        artifact, proof = action["artifact"], files[action["artifact"]["fileName"]]
        listed = work.inside(f"apt-cache show {action['name']}={action['afterVersionRaw']} | sed -n 's/^SHA256: //p'")
        trust = [one for one in plan["trust"] if one["repository"] == artifact["repository"]]
        expect(proof["sha256"] == artifact["sha256"] in listed.split() and proof["signature"] == "trusted-release"
               and trust and artifact["repository"] in plan["inputs"]["packageLists"],
               f"{artifact['fileName']}: file, package list and signed release {artifact['repository']} fit together")
    print("guest:", json.dumps(work.environment["generations"][0]["guest"], indent=2))
    expect(lab.text("echo '{\"a\": [1, 2]}' | scud exec work -- jq .a[1]") == "2", "the program works")
    expect(lab.user("command -v jq").stdout.startswith("/usr/bin/jq") or lab.user("command -v jq").returncode != 0,
           "and is not a program of the host")
    again = work.scud("install jq --dry-run")
    expect(again["status"] == "unchanged", "installing it again changes nothing")
    stale = work.scud(f"install jq --plan {plan['id']}")
    expect(stale["status"] == "unchanged" and work.dpkg() == after, "nor does the old approval")

    # libjq-dev needs the same library.
    work.change("install libjq-dev")
    preview = work.plan("remove jq")
    expect("libjq1" not in preview["leftovers"]["unneeded"], "another package still needs the library")
    expect(work.blocked("remove libjq1") == {"required-by"}, "the library itself cannot go")
    work.change("remove jq")
    left = work.dpkg()
    expect("jq" not in left and left["libjq1"][1] == "installed", "jq is gone, its library stays")
    expect(lab.user("scud exec work -- jq --version").returncode == 127, "and nothing starts it any more")

    work.change("install nano")
    work.inside("echo '# mine' >> /etc/nanorc")
    kept = work.plan("remove nano")["leftovers"]["keptConfiguration"]
    expect("/etc/nanorc" in kept, f"the preview names what stays: {kept}")
    work.change("remove nano")
    expect(work.dpkg()["nano"][1] == "config-files" and work.inside("tail -1 /etc/nanorc") == "# mine",
           "the changed configuration stays; nothing is purged")
    expect("nano" not in work.installed() and lab.user("scud exec work -- nano --version").returncode == 127,
           "that does not count as installed")
    # `hello` belongs to one architecture. The version that it replaces fitted all of them.
    work.inside("""set -e; mkdir -p /root/hello/DEBIAN; cd /root
        printf 'Package: hello\\nVersion: 1.0\\nArchitecture: all\\nMaintainer: x\\nDescription: x\\n' > hello/DEBIAN/control
        dpkg-deb --build hello > /dev/null; dpkg -i hello.deb > /dev/null""")
    receipt = work.change("install hello")
    expect([action["beforeVersionRaw"] for action in receipt["plan"]["actions"]] == ["1.0"],
           "a package that gets another architecture is replaced like any other")
    work.change("remove hello")

    listed = work.scud("list")["payload"]["packages"]
    expect(all(package["cause"] != "external" for package in work.scud("list")["payload"]["changes"]) and listed,
           "Scud's own changes are not called external")
    external = sorted(set(inventory) - set(work.installed()))
    expect(external == [], "no package from before is missing")
    expect(lab.host() == host, "the host's packages, repositories and keyrings are unchanged")


def refusals(work):
    heading("Files and plans that change on the way")
    cache = "/var/cache/apt/archives"
    plan = work.plan("install jq")
    file = next(a["artifact"]["fileName"] for a in plan["actions"] if a["name"] == "jq")
    before = work.dpkg()
    # APT itself only looks at the size of a file that it already has.
    work.inside(f"cd /root && apt-get download jq && cp jq_*.deb '{cache}/{file}' && "
                f"printf X | dd of='{cache}/{file}' bs=1 seek=200 conv=notrunc 2> /dev/null")
    damaged = work.scud(f"install jq --plan {plan['id']}")
    expect(damaged["codes"] == ["verification-failed"] and work.dpkg() == before,
           "a file with another content is refused, although its name and size fit")
    work.inside(f"rm -f '{cache}/{file}'")

    # The root's own hook runs under dpkg's lock, right before Scud's check.
    hook = f"printf X | dd of={cache}/{file} bs=1 seek=200 conv=notrunc 2> /dev/null; true"
    work.inside(f"""printf '%s\\n' 'DPkg::Pre-Install-Pkgs {{ "{hook}"; }};' > /etc/apt/apt.conf.d/00-swap""")
    swapped = work.scud(f"install jq --plan {work.plan('install jq')['id']}")
    print(swapped["codes"], swapped["payload"]["receipt"]["outcome"])
    expect(swapped["codes"] == ["stale-plan"] and swapped["payload"]["receipt"]["outcome"]["state"] == "not-applied"
           and work.dpkg() == before, "a file that is exchanged after the last check stops APT before dpkg starts")
    expect(work.state() == "ready", "the environment stays usable")
    work.inside(f"rm -f /etc/apt/apt.conf.d/00-swap '{cache}/{file}'")

    plan = work.plan("install jq")
    work.inside("printf 'Package: jq\\nPin: release n=noble, a=noble\\nPin-Priority: 1001\\n' > /etc/apt/preferences.d/jq")
    moved = work.scud(f"install jq --plan {plan['id']}")
    expect(moved["codes"] == ["stale-plan"] and work.dpkg() == before, "a candidate that changed needs a new approval")
    work.inside("rm /etc/apt/preferences.d/jq")


def failures(work):
    heading("Changes that do not end well")
    # The trigger of libc-bin runs this after every new library.
    work.inside(f"cp -a /usr/sbin/ldconfig /root/ldconfig && printf \"{FAILING}\" > /usr/sbin/ldconfig")
    failed = work.scud(f"install libyaml-0-2 --plan {work.plan('install libyaml-0-2')['id']}")
    receipt = failed["payload"]["receipt"]
    print(json.dumps({"codes": failed["codes"], "completion": receipt["completion"], "outcome": receipt["outcome"]},
                     indent=2))
    incomplete = {name for name, (_, state) in work.dpkg().items() if state not in ("installed", "config-files")}
    expect(incomplete and failed["status"] == "partial" and receipt["outcome"]["state"] == "needs-repair",
           f"dpkg could not finish {incomplete}, and Scud calls that partial")
    expect(all(any(name in problem and "only" in problem for problem in receipt["outcome"]["problems"])
               for name in incomplete), "the receipt says which package is incomplete")
    expect(work.state() == "needs-repair", "the environment says so too")
    expect("incomplete" in work.blocked("remove libyaml-0-2"), "nothing else is changed on top of it")
    expect(work.lab.user("scud exec work -- true").returncode == 125, "and nothing is started in it")
    work.scud_reconcile()
    expect(work.state() == "needs-repair", "a look at it repairs nothing")
    work.inside("cp -a /root/ldconfig /usr/sbin/ldconfig && dpkg --configure -a")
    work.scud_reconcile()
    expect(work.state() == "ready", "once dpkg has finished, it can be used again")
    work.change("remove libyaml-0-2")

    # A command that is killed cannot take the approved change back. APT goes on in the root.
    plan = work.plan("update")
    print(f"     an update of {len(plan['actions'])} packages, remarks {plan['remarks']}")
    running = f"podman top {work.root} args 2> /dev/null | grep -q 'dpkg .*--status-fd'"
    line = f"update --plan {plan['id']} --request killed"
    work.lab.user(f"scud {line} --env work > /dev/null 2>&1 & builder=$!; until {running} || "
                  f"! kill -0 $builder; do :; done; kill -KILL $builder")
    expect(work.state() == "updating", "Scud was killed while dpkg worked")
    during = work.scud("list")
    expect(during["codes"] in (["backend-busy"], []), f"a look in between says {during['codes']}")
    expect(work.scud(f"install jq --plan {plan['id']}")["status"] != "success", "and nothing else starts")
    expect(work.scud(line)["codes"][0] in ("operation-unresolved", "backend-busy"), "nor the same request again")
    for _ in range(150):
        done = work.scud_reconcile()
        if done["codes"] != ["backend-busy"]:
            break
        time.sleep(2)
    print(json.dumps({"status": done["status"], "codes": done["codes"]}))
    outcome = done["payload"]["operations"][0]["outcome"]
    expect(outcome["state"] == "succeeded" and not outcome["problems"],
           "APT finished alone, and its log and the packages prove it")
    [operation] = done["payload"]["operations"]
    events = [(one["ordinal"], one["state"], one["authority"]["kind"]) for one in operation["events"]]
    print(f"     {events}")
    expect([state for _, state, _ in events] == ["planned", "verified", "reconciled", "finalized"],
           "nobody heard APT's report, and the history says so")
    again = work.scud(line)
    expect(again["status"] == "unchanged" and again["payload"]["receipt"] == operation,
           "the same request has that answer now, and starts nothing")
    found = work.dpkg()
    expect(all(found[action["name"]] == [action["afterVersionRaw"], "installed"] for action in plan["actions"]),
           "every package has the planned version")
    expect(work.state() == "ready" and work.scud("update --dry-run")["status"] == "unchanged", "nothing is left to do")

    # When the whole root stops, nobody finishes anything.
    plan = work.plan("install python3")
    work.lab.user(f"scud install python3 --env work --plan {plan['id']} > /dev/null 2>&1 & builder=$!; until {running} "
                  f"|| ! kill -0 $builder; do :; done; kill -KILL $builder; podman kill {work.root}")
    done = work.scud_reconcile()
    outcome = done["payload"]["operations"][0]["outcome"]
    print(json.dumps({"status": done["status"], "codes": done["codes"], "problems": outcome["problems"][:4]}, indent=2))
    expect(outcome["state"] in ("needs-repair", "not-applied") and done["status"] in ("partial", "success"),
           "an interrupted change is not called a success")
    rebuilt = work.lab.scud("rebuild work")
    expect(rebuilt["status"] == "success", "a rebuild gives a clean root in any case")
    work.root = rebuilt["payload"]["environment"]["generations"][1]["root"]
    expect("jq" not in work.dpkg() and work.state() == "ready", "without the packages of the old one")


def elsewhere(work):
    heading("Requests that fit no environment")
    host = work.lab.host()
    done = json.loads(work.lab.user("scud install jq --env nowhere --json").stdout)
    expect([one["code"] for one in done["diagnostics"]] == ["target-not-configured"], "an unknown name is no other place")
    work.lab.text(f"podman rm {work.root}")
    lost = work.scud("install jq")
    print(lost["codes"], lost["progress"].strip())
    expect(lost["status"] == "failed" and lost["payload"] is None, "a root that is gone is an error")
    expect(work.lab.host() == host, "and the host was not asked instead")
    work.lab.scud("remove work --yes")
    work.lab.text(f"podman volume rm {work.environment['dataVolumes'][0]}")


def reconcile(work):
    done = work.lab.user("scud reconcile --json")
    result = json.loads(done.stdout)
    print("     " + "\n     ".join(done.stderr.splitlines()))
    codes = [diagnostic["code"] for diagnostic in result["diagnostics"]]
    return {**result, "codes": codes, "progress": done.stderr}


Packages.scud_reconcile = reconcile


def check_packages(lab):
    started = time.monotonic()
    work = Packages(lab)
    for step in (lists, solver, lifecycle, refusals, failures, elsewhere):
        step(work)
    print(f"{time.monotonic() - started:.0f} seconds")
