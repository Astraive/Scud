"""One package from two authorities, from the search to its removal, and what each authority has at every step."""
import hashlib
import json
import shlex
import time

from exports import Host
from lifecycle import clean, expect, heading
from routing import Routing, configure, forget

ALIAS = "ubuntu-jq"
WORK = "create {{}} --distro ubuntu --release 24.04 --yes --share project={}"
# Each line is a package with its version, or one that somebody asked for.
APT = ("dpkg-query -W -f '${Package}:${Architecture} ${Version} ${db:Status-Abbrev}\\n'",
       "apt-mark showmanual", "manual ", "/etc/apt /var/lib/apt/lists /usr/share/keyrings")
PACMAN = ("pacman -Q", "pacman -Qqe", "explicit ", "/etc/pacman.conf /etc/pacman.d /var/lib/pacman/sync")


def files(places):
    # The directory of a download in progress and the lock are no repository.
    # All roots are required on the pinned targets; do not silently omit a
    # missing path or mask find/sha256sum's failure with a sort pipeline.
    return f"find {places} -type f ! -path '*/partial/*' ! -name lock -exec sha256sum {{}} +"


def observe(read, authority, spec, privileged=False):
    inventory, reasons, prefix, places = spec
    packages = read(inventory).splitlines()
    expect(bool(packages), f"{authority} package inventory is nonempty")
    packages += [prefix + line for line in read(reasons).splitlines()]
    repositories = read(("sudo " if privileged else "") + files(places)).splitlines()
    expect(bool(repositories), f"{authority} repository inventory is nonempty")

    def repository_key(row):
        digest, separator, name = row.partition("  ")
        digest = digest.removeprefix("\\")  # GNU sha256sum escapes unusual filenames.
        if not (separator and name.startswith("/") and len(digest) == 64
                and all(character in "0123456789abcdef" for character in digest)):
            expect(False, f"{authority} returned a malformed repository hash row")
        return name

    return {
        (authority, "packages"): packages,
        (authority, "repositories"): sorted(repositories, key=repository_key),
    }


class Slice(Host):
    """The host's own package manager and one APT for each root, each read with its own tools and never by Scud."""

    def __init__(self, lab, native):
        super().__init__(lab, native, names=())
        self.home = lab.text("echo ~")
        self.create("play")
        lab.text("mkdir -p ~/scud-code/src ~/scud-secret && echo '{\"name\": \"code\"}' > ~/scud-code/src/data.json "
                 "&& echo '{\"name\": \"secret\"}' > ~/scud-secret/data.json && ln -s ~/scud-secret ~/scud-code/out")
        self.create("work", WORK.format(f"{self.home}/scud-code"))

    def operator(self, script):
        done = self.lab.operator(script)
        expect(done.returncode == 0, f"the operator can run: {script}")
        return done.stdout

    def now(self):
        """Every authority with its packages and, apart from them, its repositories."""
        state = observe(self.operator, "host", PACMAN if self.native else APT, privileged=True)
        for name in self.roots:
            state.update(observe(lambda command: self.inside(name, command, raw=True), name, APT))
        return state

    def unmanaged(self):
        """The files of the user that are neither Scud's records, Podman's storage nor GitHub's running job."""
        others = (".local/share/containers", ".local/share/scud", ".local/state/scud", ".config/scud", ".cache", "work",
                  "actions-runner", "runners")
        places = " -o ".join(f"-path ./{place}" for place in others)
        return set(self.lab.text(f"cd ~ && find . \\( {places} \\) -prune -o -type f -exec sha256sum {{}} +").splitlines())


def changed(before, after):
    """Which part of which authority is not what it was. Equal numbers of packages say nothing."""
    return {" ".join(key) for key in before if before[key] != after[key]}


def show(moment, state):
    """One digest for the packages and one for the repositories of each authority."""
    print(f"     {moment}:")
    for key, text in state.items():
        digest = hashlib.sha256("\n".join(text).encode()).hexdigest()
        print(f"       {' '.join(key)}: {len(text)} lines, {digest}")


def lines(before, after, name):
    key = (name, "packages")
    return set(after[key]) - set(before[key]), set(before[key]) - set(after[key])


def check_slice(lab, native):
    heading("The records of each authority")
    print("     " + lab.text("scud --version"))
    # The libraries are taken away later and have to come back in the same version.
    ready = ("sudo pacman -S --noconfirm --needed jq" if native
             else "sudo apt-get update -qq && sudo apt-get install -qq --yes --only-upgrade jq libjq1 libonig5")
    for attempt in range(3):
        done = lab.operator(ready)
        if done.returncode == 0:
            break
        # This is before anything is measured. A mirror that does not answer is no result of this test.
        print(f"     attempt {attempt + 1}: {done.stdout}{done.stderr}")
        time.sleep(20)
    expect(done.returncode == 0, "the host has a jq of its own")
    host = Slice(lab, native)
    start = host.now()
    routing = Routing(lab, native)
    configure(routing, host.roots["play"], [host.ids["play"], host.ids["work"]])
    refresh(host)
    providers(host)
    first(host, routing)
    directory(host)
    expect(not any(name.startswith("host ") for name in changed(start, host.now())),
           "in the end, the host's packages and repositories are what they were")
    forget(routing)
    clean(lab)
    lab.text("rm -r ~/scud-code ~/scud-secret ~/.local/share/scud/exports ~/.local/share/scud/intents.json")


def refresh(host):
    heading("Package lists of a root and those of the host")
    host.inside("play", "rm -rf /var/lib/apt/lists/*_*")
    before = host.now()
    expect(host.scud("sources refresh --env play")["status"] == "success", "the root fetches its lists")
    after = host.now()
    show("before the root fetched its lists", before)
    show("after that", after)
    print(f"     changed: {changed(before, after)}")
    expect(changed(before, after) == {"play repositories"}, "only the repositories of that root changed, and no package")
    # The control: the comparison has to notice a source of the host, although no package changed.
    source = "/etc/pacman.d/scud-control" if host.native else "/etc/apt/sources.list.d/scud-control.list"
    host.operator(f"echo '# control' | sudo tee {source}")
    control = host.now()
    expect(changed(after, control) == {"host repositories"}
           and len(control["host", "packages"]) == len(after["host", "packages"]),
           "a new source file of the host is found although the number of packages is equal")
    host.operator(f"sudo rm {source}")
    expect(changed(after, host.now()) == set(), "without it everything is as before")


def closure(host):
    plan = host.scud("install jq --env play --dry-run")["payload"]["plan"]
    expect(plan["blockers"] == [] and {one["artifact"]["sourceId"] for one in plan["actions"]} == {"ubuntu"},
           "everything that jq needs comes from the root's own source")
    return {(one["name"], one["afterVersionRaw"], one["artifact"]["repository"]) for one in plan["actions"]}


def providers(host):
    heading("A library that both have under one name")
    if host.native:
        # The file is `libonig.so.5` in both distributions.
        expect("libonig.so.5" in host.operator("ls /usr/lib/"), "the host has the library")
        take, give = "sudo pacman -Rdd --noconfirm oniguruma", "sudo pacman -S --noconfirm --asdeps oniguruma"
    else:
        host.operator("mkdir -p /tmp/scud-debs && cd /tmp/scud-debs && apt-get download libjq1 libonig5")
        expect("libonig5" in host.operator("dpkg-query -W libjq1 libonig5"), "the host has the libraries")
        take = "sudo dpkg --remove --force-depends libjq1 libonig5"
        give = "sudo dpkg --install /tmp/scud-debs/*.deb && rm -r /tmp/scud-debs"
    before = host.now()
    with_library = closure(host)
    host.operator(take)
    without = closure(host)
    host.operator(give)
    print(f"     {sorted(with_library)}")
    expect(with_library == without and {name for name, _, _ in without} >= {"jq", "libjq1", "libonig5"},
           "the root's solver chooses the same packages with and without the host's library")
    expect(changed(before, host.now()) == set(), "the host has it again, and no root changed")
    # Now only the host has one.
    pin = "/etc/apt/preferences.d/scud"
    host.inside("play", f"printf 'Package: libonig5\\nPin: release *\\nPin-Priority: -1\\n' > {pin}")
    refused = host.scud("install jq --env play --dry-run")
    blockers = refused["payload"]["plan"]["blockers"]
    print(json.dumps(blockers, indent=2))
    expect(refused["codes"] == ["plan-blocked"] and {one["code"] for one in blockers} == {"unsatisfied-dependency"},
           "without a provider of its own the root cannot have jq, whatever the host has")
    host.inside("play", f"rm {pin}")
    expect(changed(before, host.now()) == set(), "a refusal changes nothing")


def first(host, routing):
    heading("Search, choose, install, start and remove")
    lab = host.lab
    own = host.run("command -v jq && jq --version")
    expect(own[0] == 0, f"the host has its own jq: {' '.join(own[1].split())}")
    files_before, before = host.unmanaged(), host.now()
    show("before the installation", before)
    rows = [one for one in host.scud("search jq")["payload"]["candidates"] if one["name"] == "jq"]
    for one in rows:
        print(f"     {one['sourceId']}:{one['repository']}/{one['name']} {one['versionRaw']} {one['arch']}")
    names = [one["sourceId"] for one in rows]
    expect(names == (["arch"] if host.native else []) + ["ubuntu-24.04", "ubuntu-updates"], "each source has its own candidate")

    line = "install ubuntu-updates:jq"
    shown = host.scud(f"{line} --dry-run")
    plan, fits = shown["payload"]["plan"], shown["payload"]["routing"]["environments"]
    print(json.dumps({"id": plan["id"], "target": plan["target"], "environments": fits,
                      "actions": [[one["effect"], one["name"], one["afterVersionRaw"]] for one in plan["actions"]]}, indent=2))
    expect(plan["target"]["environmentId"] == host.ids["play"] and {one["name"]: one["misfits"] for one in fits}
           == {"play": [], "work": ["access"]}, "it goes into the root that reaches nothing of the user")
    expect(changed(before, host.now()) == set(), "a preview changes nothing")
    line = f"{line} --plan {plan['id']} --request slice"
    done = host.scud(line)
    receipt = done["payload"]["receipt"]
    print(f"     operation {receipt['operationId']}: {receipt['outcome']['state']}")
    for event in receipt["events"]:
        print(f"       {event['ordinal']}. {event['state']} at {event['at']}, by {event['authority']}")
    during = host.now()
    show("with the package", during)
    again = host.scud(line)
    expect(again["status"] == "unchanged" and again["payload"]["receipt"] == receipt and host.now() == during,
           "the same request again has the recorded answer and changes nothing")
    added, gone = lines(before, during, "play")
    planned = {(one["name"], one["afterVersionRaw"]) for one in plan["actions"]}
    found = {(line.split()[0].split(":")[0], line.split()[1]) for line in added if not line.startswith("manual ")}
    expect(done["status"] == "success" and changed(before, during) == {"play packages"} and found == planned,
           "exactly the planned packages are new in dpkg, and no other authority changed")
    expect({line for line in added if line.startswith("manual ")} == {"manual jq"}
           and {line.split()[0].split(":")[0] for line in gone} <= {name for name, _ in planned}, "and only jq was asked for")
    if host.native:
        listed = {one["name"]: one["versionRaw"] for one in host.scud("list")["payload"]["packages"]}
        guest = {one["name"]: one["versionRaw"] for one in host.scud("list --env play")["payload"]["packages"]}
        instances = {("native", listed["jq"]), (host.ids["play"], guest["jq"])}
        print(f"     instances of jq: {sorted(instances)}")
        expect(len(instances) == 2 and f"jq {listed['jq']}" in before["host", "packages"], "one name, two instances")

    export = host.export(f"jq --env play --as {ALIAS}")[1]
    provider = export["provider"]
    version = dict(planned)["jq"]
    print(json.dumps({"export": export["id"], "provider": provider}, indent=2))
    expect((provider["environmentId"], provider["package"], provider["versionRaw"]) == (host.ids["play"], "jq", version),
           "the command leads to what the plan has chosen")
    text = host.run(f"{ALIAS} --version < /dev/null")[1].strip()
    expect(version.startswith(text.removeprefix("jq-")) and host.origin(ALIAS) == "play", f"it says {text}, from its own root")
    expect(host.run(f"echo '{{\"a\": [1, 2]}}' | {ALIAS} .a[1]") == (0, "2\n", ""), "a filter works")
    expect(host.run("command -v jq && jq --version") == own, "`jq` is the host's own as before")

    preview = host.scud("remove jq --env play --dry-run")["payload"]
    expect([one["name"] for one in preview["removal"]["exports"]] == [ALIAS], "the plan of the removal names the command")
    host.change("remove jq --env play")
    expect(host.run(f"command -v {ALIAS}")[0] != 0 and ALIAS not in {one["name"] for one in host.exports()}
           and lab.user(f"test -e ~/.local/bin/{ALIAS}").returncode != 0, "the command is gone, also from the record")
    listed = {one["name"] for one in host.scud("list --env play")["payload"]["packages"]}
    expect("jq" not in listed, "and so is the package")
    expect(host.run("command -v jq && jq --version") == own, "the host's own still answers")
    new = {one["name"] for one in plan["actions"] if one["effect"] == "install"} - {"jq"}
    for name in sorted(new, key=lambda name: name != "libjq1"):
        host.change(f"remove {name} --env play")
    after = host.now()
    show("after the removal", after)
    expect(changed(before, after) == set(), "after its dependencies everything is as before, in every authority")
    different = files_before ^ host.unmanaged()
    print(f"     {len(files_before)} files, different: {sorted(different)}")
    expect(not different, "no other file of the user was changed, added or left")
    # The control: the same comparison with a change of the host in it.
    mark, back = (("sudo pacman -D --asexplicit oniguruma", "sudo pacman -D --asdeps oniguruma") if host.native
                  else ("sudo apt-mark manual libonig5", "sudo apt-mark auto libonig5"))
    host.operator(back)
    clean_state = host.now()
    host.operator(mark)
    drift = changed(clean_state, host.now())
    expect(drift == {"host packages"}, "a change of the host's packages would have failed this")
    host.operator(back)
    expect(changed(clean_state, host.now()) == set(), "it is taken back")


def directory(host):
    heading("The directory of the caller")
    plan = host.scud("install jq --env work --dry-run")["payload"]["plan"]["id"]
    done = host.scud(f"install jq --env work --plan {plan} --request slice")
    events = done["payload"]["receipt"]["events"]
    expect(done["status"] == "success" and [one["ordinal"] for one in events] == [1, 2, 3, 4, 5]
           and {one["environmentId"] for one in events} == {host.ids["work"]},
           "the same request in this root is another operation, with a complete history of its own")
    host.lab.scud("rebuild work")
    old = host.scud(f"install jq --env work --plan {plan} --request slice")
    expect(old["codes"] == ["request-already-used"], "for the next generation of the root it is no answer")
    host.roots["work"] = host.lab.environment("work")["generations"][1]["root"]
    host.scud("sources refresh --env work")
    host.change("install jq --env work")
    export = host.export("jq --env work --as code-jq")[1]
    print(json.dumps({"export": export["id"], "provider": export["provider"]}, indent=2))
    mounts = f"podman inspect --format '{{{{json .Mounts}}}}' {host.roots['work']}"
    before = host.lab.text(mounts)
    access = host.lab.scud("inspect work")["payload"]["access"]

    def where(place):
        return host.run(f"cd {shlex.quote(place)} && scud exec work -- pwd < /dev/null")

    inside = f"{host.home}/scud-code"
    expect(where(inside) == (0, "/projects/scud-code\n", ""), "the project is /projects/scud-code")
    expect(where(f"{inside}/src")[1] == "/projects/scud-code/src\n", "and a directory in it keeps its place")
    expect(host.run(f"cd {inside}/src && code-jq -r .name data.json < /dev/null") == (0, "code\n", ""),
           "the command reads a file there by its relative name")
    # The last one is a link in the project, and the kernel names what it leads to.
    for place in (host.home, "/etc", f"{host.home}/scud-secret", f"{inside}/out"):
        expect(where(place) == (0, "/home\n", ""), f"from {place} it starts in /home")
        code, output, errors = host.run(f"cd {place} && code-jq -r .name data.json < /dev/null")
        expect(code == 2 and output == "", f"and reads nothing there: {errors.strip()}")
    # The project is replaced while the root runs, which goes on with the old one.
    replace = f"mv {inside} {inside}-old && mkdir -p {inside}/new"
    host.lab.text(f"scud exec work -- sleep 600 > /dev/null 2>&1 < /dev/null & "
                  f"until podman top {host.roots['work']} args 2> /dev/null | grep -q 'sleep 600'; do sleep 0.2; done; {replace}")
    for place in (inside, f"{inside}/new"):
        code, output, errors = where(place)
        print(f"     {code} {errors.strip()}")
        expect(code == 125 and not output and "was replaced while the root runs" in errors,
               "a program does not start in another directory than the caller's")
    host.lab.text(f"rm -r {inside} && mv {inside}-old {inside}")
    expect(where(inside)[1] == "/projects/scud-code\n", "with the old one back it goes on")
    host.lab.text("pkill -x scud")
    expect(host.lab.text(mounts) == before and host.lab.scud("inspect work")["payload"]["access"] == access,
           "none of that changed what the environment can reach")
