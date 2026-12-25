"""The metadata of a real source that gets too old: the clock goes on, and no network answers.

It changes the clock and the routes of the whole machine, so it runs only in the Arch VM.
"""
import json
import time

from lifecycle import CREATE, clean, expect, heading
from routing import SOURCES, Routing, configure, forget

# `max_age_days` is 7 by default.
DAYS = 8
ABSENT = "scud-no-such-package"
MIRROR = "http://archive.ubuntu.com/ubuntu/dists/noble/InRelease"
# These come before every route that the machine has. The login of this test is on its own link.
CUT = "sudo ip {} route add unreachable default metric 1"
JOIN = "sudo ip {} route del unreachable default metric 1"
JQ = "ubuntu-updates:jq"


class Aging(Routing):
    def __init__(self, lab):
        super().__init__(lab, native=True)
        self.root = lab.scud(CREATE.format("work"))["payload"]["environment"]["generations"][0]["root"]

    def operator(self, script):
        done = self.lab.operator(script)
        expect(done.returncode == 0, f"the operator can run: {script} {done.stderr.strip()}")
        return done.stdout

    def everything(self):
        """What a refused installation could have changed, wherever it went."""
        return {"host": self.lab.host(), "packages of the host": self.operator("pacman -Q"),
                "packages of the root": self.guest(self.root),
                "containers": self.lab.text("podman ps --all --quiet | sort"),
                "operations": self.scud("history")["payload"]["operations"]}

    def ages(self):
        listed = {one["sourceId"]: one for one in self.scud("sources list")["payload"]["sources"]}
        found = {id: (listed[id]["freshness"], listed[id]["fetchedAt"]) for id in SOURCES}
        print(f"     {found}")
        return found

    def refreshed(self):
        return [self.scud(f"sources refresh --source {id}") for id in SOURCES]

    def reaches_the_mirror(self):
        return self.lab.user(f"curl --silent --show-error --fail --max-time 20 --output /dev/null {MIRROR}").returncode == 0

    def ahead(self):
        """How far the clock of the machine is ahead of the one that started this, in days."""
        return (int(self.lab.text("date +%s")) - time.time()) / 86400


def check_freshness(lab):
    started = time.monotonic()
    heading("A real source on the day of its refresh")
    aging = Aging(lab)
    configure(aging, aging.root, [lab.environment("work")["environmentId"]])
    expect(aging.scud("sources refresh --env work")["status"] == "success", "the environment has its own lists")
    fetched = aging.ages()
    expect({freshness for freshness, _ in fetched.values()} == {"fetched"}, "both sources are fresh")
    absent = aging.scud(f"info ubuntu-updates:{ABSENT}")
    expect(absent["codes"] == ["package-not-found"], "a complete list can say that there is no such package")
    plan = aging.scud(f"install {JQ} --dry-run")["payload"]["plan"]
    expect(plan["blockers"] == [], "jq could be installed")
    before = aging.everything()

    offline(aging, fetched)
    outdated(aging, fetched, plan)
    expect(aging.everything() == before, "no package, container or operation is different, on the host and in the root")
    repaired(aging, fetched, plan)

    lab.scud("remove work --yes")
    forget(aging)
    clean(lab)
    print(f"{time.monotonic() - started:.0f} seconds")


def offline(aging, fetched):
    heading("Without a network")
    expect(aging.reaches_the_mirror(), "the mirror answers")
    for family in ("-4", "-6"):
        aging.operator(CUT.format(family))
    expect(not aging.reaches_the_mirror(), "now it does not")
    failed = aging.refreshed()
    print(f"     {[(one['status'], one['codes']) for one in failed]}")
    expect(all((one["status"], one["codes"]) == ("failed", ["source-unavailable"]) for one in failed), "a refresh fails")
    expect(aging.ages() == {id: ("retained", at) for id, (_, at) in fetched.items()},
           "the metadata of before is kept, with the time of before")


def outdated(aging, fetched, plan):
    heading(f"{DAYS} days later")
    # Nothing may set the clock right again, and no weekly job of the host may start because of it.
    aging.lab.operator("sudo systemctl stop systemd-timesyncd '*.timer'")
    aging.operator(f"sudo date --set '{DAYS} days'")
    ahead = aging.ahead()
    expect(DAYS - 0.1 < ahead < DAYS + 0.1, f"the clock of the machine is {ahead:.3f} days ahead")
    old = {id: ("expired", at) for id, (_, at) in fetched.items()}
    expect(aging.ages() == old, "both sources are too old by the clock alone")
    failed = aging.refreshed()
    expect(all(one["status"] == "failed" for one in failed) and aging.ages() == old,
           "another failed refresh makes them no newer")

    found = aging.scud(f"search {JQ}")
    print(json.dumps(found["diagnostics"], indent=2))
    names = [one["name"] for one in found["payload"]["candidates"]]
    expect("jq" in names and found["codes"] == ["source-metadata-old"],
           "a search shows what there was, with the warning that it is too old")
    said = aging.lab.user(f"scud search {JQ}").stderr
    print(f"     {said.strip()}")
    expect("too old to say what there is now" in said, "a person reads that too")
    missing = aging.scud(f"search ubuntu-updates:{ABSENT}")
    print(json.dumps(missing["diagnostics"], indent=2))
    expect(missing["payload"]["total"] == 0 and missing["codes"] == ["source-metadata-old", "insufficient-evidence"],
           "no match is no evidence that there is none")
    expect(aging.scud(f"info ubuntu-updates:{ABSENT}")["codes"] == ["insufficient-evidence"], "nor is it for one name")

    # By its source, with a plan from the days when it was fresh, and by a name that only Ubuntu has.
    for request in (JQ, f"{JQ} --plan {plan['id']}", "libjq1"):
        refused = aging.scud(f"install {request}")
        print(f"     {refused['codes']}: {refused['diagnostics'][0]['message']}")
        considered = aging.considered(refused)
        expect(refused["codes"] == ["no-eligible-candidate"] and refused["status"] != "success" and refused["target"] is None
               and considered and set(considered.values()) == {"stale-metadata"},
               f"`install {request}` installs nothing: {considered}")
    # The host's own package of that name is no replacement, but it is the answer to the plain name.
    plain = aging.considered(aging.scud("install tree --dry-run"))
    expect({name.split(":")[0]: decision for name, decision in plain.items()}
           == {"arch": "selected", "ubuntu-24.04": "stale-metadata"}, f"a plain name is the host's: {plain}")


def repaired(aging, fetched, plan):
    heading("With the right clock and the network again")
    aging.operator(f"sudo date --set '{DAYS} days ago'")
    ahead = aging.ahead()
    expect(abs(ahead) < 0.01, f"the clock is right again, {ahead * 86400:.0f} seconds ahead")
    for family in ("-4", "-6"):
        aging.operator(JOIN.format(family))
    expect(aging.reaches_the_mirror(), "the mirror answers again")
    results = aging.refreshed()
    if any(one["status"] != "success" for one in results):
        print(json.dumps([one["diagnostics"] for one in results], indent=2))
    now = aging.ages()
    expect(all(one["status"] == "success" for one in results)
           and all(freshness == "fetched" and at > fetched[id][1] for id, (freshness, at) in now.items()),
           "a refresh makes both fresh, with a new time")
    expect(aging.scud(f"info ubuntu-updates:{ABSENT}")["codes"] == ["package-not-found"], "no match means something again")
    done = aging.scud(f"install {JQ} --plan {plan['id']}")
    if done["status"] != "success":
        print(json.dumps(done["diagnostics"], indent=2))
    expect(done["status"] == "success" and done["target"]["environmentId"] == plan["target"]["environmentId"],
           "the same request installs jq now")
    expect(any(line.startswith("jq\t") for line in aging.guest(aging.root)), "dpkg has it")
