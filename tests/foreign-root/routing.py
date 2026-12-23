"""One name from two authorities: the host's own package manager and Ubuntu, each with its real package lists."""
import json

from lifecycle import CREATE, clean, expect, heading

KEYRING = "/usr/share/keyrings/ubuntu-archive-keyring.gpg"
SETTINGS = """
[[sources]]
id = "{id}"
ecosystem = "apt"
distribution = "ubuntu"
release = "24.04"
suite = "{suite}"
origin = "Ubuntu"
arch = "amd64"
repositories = ["main", "universe"]
mirrors = ["http://archive.ubuntu.com/ubuntu"]
keyring = "{home}/ubuntu.gpg"
"""
# The release as it came out, and its later corrections, which a root prefers.
SOURCES = {"ubuntu-24.04": "noble", "ubuntu-updates": "noble-updates"}
SIGNED_BY = "F6ECB3762474EDA9D21B7022871920D1991BC93C"


class Routing:
    def __init__(self, lab, native):
        self.lab, self.native = lab, native

    def scud(self, arguments):
        done = self.lab.user(f"scud {arguments} --json")
        result = json.loads(done.stdout)
        return {**result, "codes": [diagnostic["code"] for diagnostic in result["diagnostics"]]}

    def considered(self, result):
        return {f"{one['sourceId']}:{one['repository']}/{one['name']}": one["decision"]
                for one in result["payload"]["routing"]["considered"]}

    def guest(self, root):
        """What dpkg has. The root is asked without Scud and left as it was."""
        return self.lab.text(f"podman start {root} > /dev/null && podman exec {root} dpkg-query -W; "
                             f"podman stop --time 0 {root} > /dev/null").splitlines()


def check_routing(lab, native):
    """`native` says whether the host has pacman, which Scud reads there."""
    routing = Routing(lab, native)
    heading("Two sources with the same name")
    root = lab.scud(CREATE.format("work"))["payload"]["environment"]["generations"][0]["root"]
    lab.text(f"podman cp {root}:{KEYRING} ~/ubuntu.gpg")
    home = lab.text("echo ~")
    lab.text("mkdir -p ~/.config/scud && cat > ~/.config/scud/settings.toml << 'END'\n"
             + "schema = 1\n"
             + "".join(SETTINGS.format(id=id, suite=suite, home=home) for id, suite in SOURCES.items())
             + "END")
    environment = lab.environment("work")["environmentId"]
    for id in SOURCES:
        review = routing.scud(f"sources approve {id}")["payload"]["review"]
        expect(SIGNED_BY in review["keys"], "the review shows the fingerprint that Ubuntu publishes")
        routing.scud(f"sources approve {id} --policy {review['policyRevision']}")
        fetched = routing.scud(f"sources refresh --source {id}")
        if fetched["status"] != "success":
            print(json.dumps(fetched["diagnostics"], indent=2))
        [source] = fetched["payload"]["sources"]
        print(json.dumps({**source["snapshot"], "pages": len(source["snapshot"]["pages"])}, indent=2))
        expect(fetched["status"] == "success" and source["environments"] == [environment],
               f"{id} knows the environment that has the same release")

    host, guest = lab.host(), routing.guest(root)
    lookups(routing, environment)
    chosen = choices(routing, environment)
    expect(routing.guest(root) == guest and lab.host() == host,
           "neither the searches nor the previews changed a package of the host or the root")
    install(routing, environment, root, guest, chosen)
    refusals(routing, environment, root)
    expect(lab.host() == host, "the host's packages, repositories and keyrings are unchanged")
    lab.text("rm -r ~/.config/scud ~/.local/share/scud/sources ~/ubuntu.gpg")
    clean(lab)


def lookups(routing, environment):
    found = routing.scud("search jq")
    rows = [one for one in found["payload"]["candidates"] if one["name"] == "jq"]
    print(json.dumps([{key: one[key] for key in ("sourceId", "ecosystem", "distribution", "release", "repository", "name",
                                                 "versionRaw", "arch", "installed", "environments")} for one in rows],
                     indent=2))
    ubuntu = next(one for one in rows if one["sourceId"] == "ubuntu-updates")
    expect(ubuntu["environments"] == [environment] and ubuntu["installed"] is None,
           "Ubuntu's jq names its environment. What a stopped one has installed is not known, not nothing")
    if routing.native:
        expect([one["sourceId"] for one in rows] == ["arch", *SOURCES], "Arch's jq is beside it")
    again = routing.scud("search jq")["payload"]["candidates"]
    expect(again == found["payload"]["candidates"], "the same question has the same answer")
    state = routing.lab.scud("list")["payload"]["observed"][0]["state"]
    expect(state == "stopped", "nobody started the environment for that")


def choices(routing, environment):
    """The decisions about a plain name and one with its source."""
    heading("Which one an installation is about")
    before = routing.scud("install ubuntu-updates:jq --dry-run")
    expect(before["codes"] == ["backend-unavailable"] and before["target"]["environmentId"] == environment,
           "without package lists the environment has no answer, and the host is not asked instead")
    expect(routing.scud("sources refresh --env work")["status"] == "success", "it gets its lists")
    if routing.native:
        plain = routing.scud("install jq --dry-run")
        print(json.dumps(routing.considered(plain), indent=2))
        expect(plain["target"]["environmentId"] == "native"
               and routing.considered(plain) == {"arch:extra/jq": "selected",
                                                 **{f"{id}:main/jq": "native-preferred" for id in SOURCES}},
               "a plain name is the native package, and the plan names the others")
    old = routing.scud("install ubuntu-24.04:jq --dry-run")
    [blocker] = old["payload"]["plan"]["blockers"]
    print(f"     {blocker['message']}")
    expect(blocker["code"] == "unsatisfied-dependency" and old["target"]["environmentId"] == environment,
           "the first jq of the release does not fit the root's newer library, and nothing else is taken for it")
    named = routing.scud("install ubuntu-updates:jq --dry-run")
    plan = named["payload"]["plan"]
    print(json.dumps({**plan, "actions": [action["name"] for action in plan["actions"]]}, indent=2))
    expect(named["target"]["environmentId"] == environment
           and routing.considered(named) == {"ubuntu-updates:main/jq": "selected"}, "with its source it is Ubuntu's")
    listed = routing.scud("info ubuntu-updates:jq")["payload"]["package"]
    own = next(action for action in plan["actions"] if action["name"] == "jq")
    expect((own["afterVersionRaw"], own["artifact"]["sha256"]) == (listed["versionRaw"], listed["artifactSha256"]),
           "APT plans the version and the file that the source lists")
    return plan


def install(routing, environment, root, before, plan):
    heading("Installing the chosen candidate")
    done = routing.scud(f"install ubuntu-updates:jq --plan {plan['id']}")
    receipt = done["payload"]["receipt"]
    print(json.dumps({"target": done["target"], "outcome": receipt["outcome"]}, indent=2))
    expect(done["status"] == "success" and receipt["plan"]["target"]["environmentId"] == environment,
           "it is installed in its environment")
    names = {line.split("\t")[0].split(":")[0] for line in set(routing.guest(root)) - set(before)}
    expect(names == {action["name"] for action in plan["actions"]}, f"dpkg has {', '.join(sorted(names))} more")
    expect(routing.lab.text("echo '[7]' | scud exec work -- jq .[0]") == "7", "it works there")
    expect(routing.scud("install ubuntu-updates:jq")["status"] == "unchanged", "doing it again changes nothing")
    leaving = routing.scud("sources disable ubuntu-updates --dry-run")["payload"]["switch"]
    expect("jq" in {one["name"] for one in leaving["dependants"]}, "the source knows what came from it")


def refusals(routing, environment, root):
    heading("Requests that have no fallback")
    routing.scud("sources disable ubuntu-24.04")
    disabled = routing.scud("install ubuntu-24.04:nano --dry-run")
    expect(disabled["codes"] == ["no-eligible-candidate"] and disabled["target"] is None,
           "a disabled source gives nothing, whatever the host has")
    routing.scud("sources enable ubuntu-24.04")
    if routing.native:
        native = routing.scud("install ubuntu-24.04:nano --env native --dry-run")
        expect(native["codes"] == ["source-conflict"], "the host is no place for it")
    second = routing.lab.scud(CREATE.format("play"))["target"]["environmentId"]
    several = routing.scud("install ubuntu-24.04:nano --dry-run")
    expect(several["codes"] == ["target-ambiguous"], "two environments that fit are a question")
    chosen = routing.scud("install ubuntu-24.04:nano --dry-run --env work")
    expect(chosen["target"]["environmentId"] == environment, "and `--env` answers it")
    routing.lab.scud(f"remove {second} --yes")
    routing.lab.text(f"podman rm {root}")
    lost = routing.scud("install ubuntu-24.04:nano")
    expect(lost["status"] == "failed" and lost["target"]["environmentId"] == environment,
           "an environment whose root is gone is an error, and nothing else is tried")
