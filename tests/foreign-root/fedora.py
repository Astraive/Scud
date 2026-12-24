"""What is special about a root with DNF 5 and RPM."""
import json
import time

from lifecycle import expect, heading

# Stands in the place of dnf5 and hands everything on, except what a check wants to change.
WRAPPER = """set -e
mv /usr/bin/dnf5 /usr/bin/dnf5.real
printf '%s\\n' '#!/bin/sh' 'case " $* " in' '{case}' 'esac' 'exec /usr/bin/dnf5.real "$@"' > /usr/bin/dnf5
chmod +x /usr/bin/dnf5"""
UNWRAP = "mv /usr/bin/dnf5.real /usr/bin/dnf5"
CACHE = "/var/cache/libdnf5"


def native(work, request="install jq"):
    """What DNF itself says to people: ` jq x86_64 0:1.8.2-5.fc45 fedora 472.4 KiB`."""
    text = work.inside(f"dnf5 --cacheonly --assumeno {request} 2> /dev/null; true")
    print("     " + "\n     ".join(text.splitlines()))
    rows = [line.split() for line in text.splitlines() if line.startswith(" ") and "replacing" not in line]
    return {(row[0], row[2].removeprefix("0:")) for row in rows if len(row) > 4 and ":" in row[2]}


def interface(work):
    heading("fedora: the interface to DNF and RPM")
    tools = work.environment["generations"][0]["guest"]["tools"]
    versions = work.inside("dnf5 --version | head -1; rpm --version; ls -l /usr/bin/dnf")
    print(versions)
    expect(tools["dnf"].startswith("5.") and tools["dnf"] in versions and tools["rpm"] in versions,
           f"DNF {tools['dnf']} and RPM {tools['rpm']} were recorded before anything was changed")
    for command, words in (("install", ("--store=", "--allow-downgrade")), ("remove", ("--store=", "--no-autoremove")),
                           ("upgrade", ("--store=",)), ("replay", ("transaction-path",)), ("history list", ("--json",))):
        offered = work.inside(f"dnf5 {command} --help")
        expect(all(word in offered for word in words), f"`dnf5 {command}` has {' and '.join(words)}")
    expect(work.inside("rpm --eval '%{_pkgverify_level}'") == "all", "RPM itself refuses a package without a signature")
    # The same name, but none of its transactions.
    work.inside("mv /usr/bin/dnf5 /usr/bin/dnf5.real; printf '#!/bin/sh\\necho reduced >&2; exit 2\\n' > /usr/bin/dnf5;"
                "chmod +x /usr/bin/dnf5")
    before = work.inside("rpm -qa | sort")
    refused = work.scud("install jq")
    print(refused["status"], refused["codes"], refused["progress"].strip())
    expect(refused["status"] != "success" and refused["payload"] is None and work.inside("rpm -qa | sort") == before,
           "a client without them is an error, and no other one is tried")
    work.inside(UNWRAP)


def identity(work):
    heading("fedora: versions with an epoch")
    found = work.scud("info vim-minimal")["payload"]["package"]
    print(json.dumps(found, indent=2))
    exact = work.inside("rpm -q --queryformat '%{EPOCH}:%{VERSION}-%{RELEASE}' vim-minimal")
    listed = work.installed()["vim-minimal"]
    expect(listed["versionRaw"] == exact and exact.startswith("2:"), f"RPM and Scud call the installed one {exact}")
    short = exact.removeprefix("2:")
    refused = work.scud(f"install 'vim-minimal={short}' --dry-run")
    print(refused["codes"])
    expect(refused["status"] != "success" and refused["payload"] is None, f"{short} without its epoch is another version")

    offered = work.inside("dnf5 --quiet --cacheonly repoquery --queryformat '%{evr}\\n' vim-minimal").splitlines()
    older = [version for version in offered if version != exact]
    expect(older, f"there is another one, {older[:1]}")
    receipt = work.change(f"install 'vim-minimal={older[0]}'")
    actions = {action["name"]: action for action in receipt["plan"]["actions"]}
    print(json.dumps(sorted(actions), indent=2))
    expect(all((action["effect"], action["beforeVersionRaw"], action["afterVersionRaw"])
               == ("downgrade", exact, older[0]) for action in actions.values()) and len(actions) > 1,
           "the preview shows both versions of each package")
    expect(work.installed()["vim-minimal"]["versionRaw"] == older[0], "RPM has the older one")
    receipt = work.change("update")
    expect(work.installed()["vim-minimal"]["versionRaw"] == found["versionRaw"], "an update brings the newest one back")
    expect(work.scud("update --dry-run")["status"] == "unchanged", "and nothing is left to do")


def checks(work):
    heading("fedora: the check of the lists and the check of the packages")
    plan = work.plan("install jq")
    print(json.dumps(plan["trust"], indent=2))
    [trust] = plan["trust"]
    expect(trust["signatureRequired"] and "releaseSigned" not in trust and len(trust["checks"]) == 2,
           "both are named, and only the second one is a signature")
    lists = f"{CACHE}/fedora-????????????????"  # `fedora-cisco-openh264` is longer
    work.inside(f"cd {lists} && cp -a repodata/repomd.xml /root/ && sed -i 's/<revision>/<revision> /' repodata/repomd.xml")
    expect(work.blocked("install jq") == {"package-lists"}, "a list that the metalink does not name offers nothing")
    work.inside(f"cp -a /root/repomd.xml {lists}/repodata/")

    # The same trusted lists and the same package, but its key is not in the approved keyring any more.
    keyring = work.environment["generations"][0]["guest"]["keyrings"][0]["path"]
    work.inside(f"cp --dereference {keyring} /root/key; cp --remove-destination $(ls /usr/share/pki/rpm-gpg/"
                f"RPM-GPG-KEY-fedora-3[0-9]-primary | tail -1) {keyring}")
    before = work.inside("rpm -qa | sort")
    refused = work.scud(f"install jq --plan {work.plan('install jq')['id']}")
    print(refused["codes"], refused["progress"].strip())
    expect(refused["codes"] == ["verification-failed"] and "no signature that" in refused["progress"]
           and work.inside("rpm -qa | sort") == before, "trusted lists do not make up for the signature of a package")
    work.inside(f"cp /root/key {keyring}")

    for path, text, reason in (("/etc/yum.repos.d/other.repo",
                                "[other]\\nname=other\\nbaseurl=http://packages.example.invalid/\\nenabled=1\\ngpgcheck=0",
                                "another repository"),
                               ("/etc/dnf/repos.override.d/other.repo", "[fedora]\\npkg_gpgcheck=0",
                                "a repository that needs no signatures any more")):
        work.inside(f"mkdir -p $(dirname {path}); printf '{text}\\n' > {path}")
        expect(work.blocked("update") == {"unapproved-source"}, f"{reason} stops everything")
        looked = work.scud("info jq")
        expect(looked["codes"] == ["verification-failed"], f"also a look: {looked['progress'].strip().splitlines()[0]}")
        work.inside(f"rm {path}")
    expect(not work.plan("install jq")["blockers"], "without them it goes on")


def refusals(work):
    heading("fedora: what DNF says and what RPM has")
    before = work.inside("rpm -qa | sort")
    plan = work.plan("install jq")
    work.inside(WRAPPER.format(case='*" replay "*) echo Complete!; exit 0 ;;'))
    claimed = work.scud(f"install jq --plan {plan['id']}")
    if "receipt" not in claimed["payload"]:
        import difflib
        dump = "dnf5 --dump-main-config; echo; echo == $?; dnf5 '--dump-repo-config=*'; echo == $?; true"
        third = work.scud("install jq --dry-run")["payload"]["plan"]
        texts = [work.inside(dump) for _ in range(2)]
        work.inside(UNWRAP)
        fourth = work.scud("install jq --dry-run")["payload"]["plan"]
        texts.append(work.inside(dump))
        for one in (plan, claimed["payload"]["plan"], third, fourth):
            print("authority:", json.dumps(one["inputs"]["authority"]), one["id"])
        for text in texts:
            print("diff:", "\\n".join(difflib.unified_diff(texts[0].splitlines(), text.splitlines(), lineterm="", n=0))[:3000])
        print(texts[0][:8000])
        print(work.inside("rpm -q dnf5 rpm; ls -la --time-style=full-iso /usr/bin/dnf5* /etc/dnf /etc/yum.repos.d; date"))
        print(json.dumps(claimed["diagnostics"], indent=2), claimed["progress"])
    expect("receipt" in claimed["payload"], "it was carried out")
    outcome = claimed["payload"]["receipt"]["outcome"]
    print(json.dumps({"status": claimed["status"], "codes": claimed["codes"], "outcome": outcome}, indent=2))
    expect(claimed["status"] != "success" and outcome["state"] != "succeeded" and outcome["problems"],
           "a DNF that reports success without a package in RPM's database does not count")
    work.inside(UNWRAP)

    # Right after Scud's last check, when it looks at the installed packages once more.
    damage = ("for file in /var/cache/scud/*/packages/jq-*.rpm; do test -e \"$file\" && "
              "printf X | dd of=\"$file\" bs=1 seek=150000 conv=notrunc 2> /dev/null; done ;;")
    work.inside(WRAPPER.format(case=f'*" repoquery --installed "*) {damage}'))
    swapped = work.scud(f"install jq --plan {work.plan('install jq')['id']}")
    print(swapped["codes"], swapped["payload"] and swapped["payload"]["receipt"]["outcome"])
    expect(swapped["codes"] == ["stale-plan"] and work.inside("rpm -qa | sort") == before,
           "a file that is exchanged after the last check stops everything before RPM starts")
    work.inside(UNWRAP)
    expect(work.state() == "ready", "the environment stays usable")

    expect("protected" in work.blocked("remove dnf5"), "DNF does not remove itself")
    work.change("install jq")
    needed = work.blocked("remove oniguruma")
    expect(needed == {"required-by"}, "a removal takes nothing else along")
    preview = work.plan("remove jq")
    expect(preview["leftovers"]["unneeded"] == ["oniguruma"], "it says what nobody needs afterwards")
    work.change("remove jq")
    work.change("remove oniguruma")


def replacement(work):
    heading("fedora: a package that takes the place of another one")
    # Old versions that Fedora does not have any more. `fonts-filesystem` replaces the first one, and
    # `wget2-wget` does not go together with the second one.
    names = "fontpackages-filesystem wget"
    work.inside(f"""set -e; dnf5 --quiet -y install rpm-build > /dev/null 2>&1; mkdir -p /root/build; cd /root/build
        for name in {names}; do
            printf 'Name: %s\\nVersion: 1\\nRelease: 1\\nSummary: x\\nLicense: MIT\\nBuildArch: noarch\\n%%description\\nx\\n%%files\\n' $name > $name.spec
            rpmbuild --quiet -bb --define '_topdir /root/build' $name.spec > /dev/null 2>&1
        done; rpm -i --nosignature RPMS/noarch/*.rpm""")
    expect("wget" in work.installed(), "both are installed")
    expect(work.blocked("install wget2-wget") == {"conflict"}, "what does not go together is in the way")
    plan = work.plan("install fonts-filesystem")
    gone = [action for action in plan["actions"] if action["effect"] == "remove"]
    print(json.dumps(gone, indent=2))
    expect([(action["name"], action["cause"]) for action in gone]
           == [("fontpackages-filesystem", {"kind": "replaced-by", "name": "fonts-filesystem"})],
           "the preview names what is replaced and by what")
    work.change("install fonts-filesystem")
    left = work.inside("rpm -qa --queryformat '%{NAME}\\n'").splitlines()
    expect("fontpackages-filesystem" not in left and "fonts-filesystem" in left, "RPM did just that")


def interruption(work):
    heading("fedora: an interruption while RPM works")
    # RPM holds this lock from its first script to its last one.
    locked = 'grep -q " WRITE .*:$(stat -c %i /usr/lib/sysimage/rpm/.rpm.lock) " /proc/locks'
    running = f"podman exec {work.root} sh -c '{locked}' 2> /dev/null"

    def interrupt(arguments, running, more=""):
        plan = work.plan(arguments)
        print(f"     {len(plan['actions'])} packages")
        work.lab.user(f"scud {arguments} --env fedora --plan {plan['id']} > /dev/null 2>&1 & builder=$!; until {running} "
                      f"|| ! kill -0 $builder; do :; done; kill -KILL $builder; {more}")
        expect(work.state() == "updating", "Scud was killed while RPM worked")
        for _ in range(60):
            done = work.scud_reconcile()
            if done["codes"] != ["backend-busy"]:
                break
            time.sleep(2)
        outcome = done["payload"]["operations"][0]["outcome"]
        print(json.dumps({"status": done["status"], "codes": done["codes"], "outcome": outcome}, indent=2))
        return plan, outcome

    plan, outcome = interrupt("install vim-enhanced", running)
    expect(outcome["state"] == "succeeded" and not outcome["problems"],
           "DNF finished alone, and its history and RPM's database prove it")
    found = work.installed()
    expect(all(found[action["name"]]["versionRaw"] == action["afterVersionRaw"] for action in plan["actions"]),
           "every package has the planned version")
    expect(work.state() == "ready", "so the environment is ready")
    # DNF's own history knows of the transaction before RPM's database knows of any package.
    begun = f"podman exec {work.root} dnf5 --quiet history list --json 2> /dev/null | grep -q Started"
    _, outcome = interrupt("install emacs-nw", begun, f"podman kill {work.root}")
    expect(outcome["state"] == "needs-repair", "when the whole root stops, nobody calls that finished or untouched")
    expect(work.state() == "needs-repair" and work.scud("install jq --dry-run")["payload"]["plan"]["blockers"]
           and work.lab.user("scud exec fedora -- true").returncode == 125, "and nobody can use the environment")
    again = work.scud_reconcile()
    print(again["progress"].strip())
    expect("stopped in the middle" in again["progress"] and work.state() == "needs-repair",
           "RPM calls every package complete, but a second look does not trust that either")
    # The way that the documentation names.
    work.lab.text(f"podman start {work.root} && podman exec {work.root} dnf5 -y --quiet install emacs-nw > /dev/null && "
                  f"podman stop --time 0 {work.root}")
    work.scud_reconcile()
    expect("emacs-nw" in work.installed() and work.state() == "ready", "it is a repair to repeat the installation")
    rebuilt = work.lab.scud("rebuild fedora")
    expect(rebuilt["status"] == "success", "a rebuild gives a clean root")
    work.root = rebuilt["payload"]["environment"]["generations"][1]["root"]
    expect(not {"vim-enhanced", "emacs-nw"} & set(work.installed()) and work.state() == "ready", "without the packages of the old one")


def check_fedora(work, neighbors, round_trip):
    interface(work)
    round_trip(work, neighbors, lambda: native(work))
    for step in (replacement, identity, checks, refusals, interruption):
        step(work)
