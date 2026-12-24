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
    environment = lab.environment("work")["environmentId"]
    configure(routing, root, [environment])

    host, guest = lab.host(), routing.guest(root)
    lookups(routing, environment)
    chosen = choices(routing, environment)
    expect(routing.guest(root) == guest and lab.host() == host,
           "neither the searches nor the previews changed a package of the host or the root")
    install(routing, environment, root, guest, chosen)
    refusals(routing, environment, root)
    lab.scud("remove work --yes")
    bootstrap(routing)
    expect(lab.host() == host, "the host's packages, repositories and keyrings are unchanged")
    forget(routing)
    clean(lab)


def configure(routing, root, environments):
    """Ubuntu's own repositories as sources, with the keys from the approved image."""
    lab = routing.lab
    lab.text(f"podman cp {root}:{KEYRING} ~/ubuntu.gpg")
    home = lab.text("echo ~")
    lab.text("mkdir -p ~/.config/scud && cat > ~/.config/scud/settings.toml << 'END'\n"
             + "schema = 1\n"
             + "".join(SETTINGS.format(id=id, suite=suite, home=home) for id, suite in SOURCES.items())
             + "END")
    for id in SOURCES:
        review = routing.scud(f"sources approve {id}")["payload"]["review"]
        expect(SIGNED_BY in review["keys"], "the review shows the fingerprint that Ubuntu publishes")
        routing.scud(f"sources approve {id} --policy {review['policyRevision']}")
        fetched = routing.scud(f"sources refresh --source {id}")
        if fetched["status"] != "success":
            print(json.dumps(fetched["diagnostics"], indent=2))
        [source] = fetched["payload"]["sources"]
        print(json.dumps({**source["snapshot"], "pages": len(source["snapshot"]["pages"])}, indent=2))
        expect(fetched["status"] == "success" and source["environments"] == environments,
               f"{id} knows every environment that has the same release")


def forget(routing):
    routing.lab.text("rm -r ~/.config/scud ~/.local/share/scud/sources ~/ubuntu.gpg")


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


def held(lab):
    """What of environments there is: the record, containers, images and volumes."""
    return lab.text("sha256sum ~/.local/share/scud/environments/registry.json; podman ps --all --format '{{.ID}} {{.Status}}'; "
                    "podman images --format '{{.ID}}'; podman volume ls --quiet")


def interrupted(routing, environment):
    """Scud and the whole root are stopped while dpkg works. Nobody named the environment."""
    lab = routing.lab
    package = "ubuntu-updates:python3"
    plan = routing.scud(f"install {package} --dry-run")["payload"]["plan"]
    expect(plan["target"]["environmentId"] == environment, "the package would go into the environment that is there")
    line = f"install {package} --plan {plan['id']} --request later"
    root = lab.environment("ubuntu-24.04")["generations"][0]["root"]
    running = f"podman top {root} args 2> /dev/null | grep -q 'dpkg .*--status-fd'"
    lab.text(f"scud {line} > /dev/null 2>&1 & builder=$!; until {running} || ! kill -0 $builder; do :; done; "
             f"kill -KILL $builder; podman kill {root}")
    before = lab.text("podman ps --all --quiet | sort")
    unknown = routing.scud(line)
    print(f"     {unknown['codes']}: {unknown['diagnostics'][0]['message']}")
    expect(unknown["codes"] == ["operation-unresolved"], "the same request says that nobody knows how it ended")
    routing.scud("reconcile")
    found = [routing.scud(asked) for asked in (line, f"{line} --env ubuntu-24.04")]
    print(f"     {[one['codes'] for one in found]}")
    expect(all(one["codes"][0] in ("needs-repair", "not-applied") and one["payload"]["receipt"]["operationId"] ==
               found[0]["payload"]["receipt"]["operationId"] for one in found),
           "and afterwards what was found, and proposes no other environment")
    expect(lab.text("podman ps --all --quiet | sort") == before, "no root was made for it")
    new = routing.scud(f"install {package} --dry-run")
    print(f"     without the request: {new['diagnostics'][:1]}")


def bootstrap(routing):
    """No environment fits, so Scud proposes one. Only somebody who accepts it makes it, and only once."""
    heading("The environment that is missing")
    lab = routing.lab
    line = "install ubuntu-updates:jq"
    before = held(lab)
    asked = routing.scud(f"{line} --dry-run")
    proposal = asked["payload"]["pending"]["proposal"]
    print(json.dumps(asked["payload"]["pending"], indent=2))
    expect(asked["codes"] == ["environment-required"] and proposal["image"]["origin"] == "docker.io/library/ubuntu"
           and proposal["scope"] == "user" and not any(row["added"] for row in proposal["access"]),
           "the preview names the image, the owner and what the environment could reach")
    expect(routing.scud(line)["payload"]["pending"]["proposal"] == proposal and held(lab) == before,
           "asking again and going away leaves no record, container, image or volume")
    # A project in its reach is more than this request asked for.
    lab.text("mkdir -p ~/scud-place && touch ~/scud-place/file")
    home = lab.text("echo ~")
    wide = lab.scud(f"create wide --distro ubuntu --release 24.04 --share project={home}/scud-place --yes")
    seen = routing.scud(f"{line} --dry-run")
    print(json.dumps(seen["payload"]["routing"]["environments"], indent=2))
    [fit] = seen["payload"]["routing"]["environments"]
    expect(fit["misfits"] == ["access"] and seen["codes"] == ["environment-required"],
           "a root that can reach a project is not taken by itself")
    routing.scud("sources refresh --env wide")
    named = routing.scud(f"{line} --dry-run --env wide")
    expect(named["target"]["environmentId"] == wide["target"]["environmentId"] and named["target"]["generation"] == 1,
           "naming it takes it, in its first generation")
    lab.scud("rebuild wide")
    routing.scud("sources refresh --env wide")
    stale = routing.scud(f"{line} --env wide --plan {named['payload']['plan']['id']}")
    print(f"     {stale['codes']}, now for generation {stale['target']['generation']}")
    expect(stale["codes"] == ["stale-plan"] and stale["target"]["generation"] == 2, "after a rebuild that plan is stale")
    lab.scud("remove wide --yes")
    lab.text("rm -r ~/scud-place")

    old = routing.scud(f"{line} --new-env {proposal['id']}")
    expect(old["codes"] == ["stale-proposal"], "another environment was made since, so the old proposal is over")
    proposal = routing.scud(f"{line} --dry-run")["payload"]["pending"]["proposal"]["id"]
    before = set(lab.text("podman ps --all --quiet").split())
    lab.text(f"""for one in 1 2; do scud {line} --new-env {proposal} --json < /dev/null > /tmp/scud-$one 2> /dev/null & done
        scud {line} --new-env {proposal} --scope system --json < /dev/null > /tmp/scud-3 2> /dev/null; wait""")
    *same, system = (json.loads(lab.text(f"cat /tmp/scud-{one} && rm /tmp/scud-{one}")) for one in (1, 2, 3))
    for one in same:
        if not one["payload"]:
            print(json.dumps(one, indent=2))
    made = [one["payload"]["routing"]["created"] for one in same]
    print(f"     made: {made}; the system's: {[one['code'] for one in system['diagnostics']]}")
    [environment] = [one for one in made if one]
    expect({one["target"]["environmentId"] for one in same} == {environment} and made.count(None) == 1,
           "two that accept it at once get one environment, which one of them made")
    expect(len(set(lab.text("podman ps --all --quiet").split()) - before) == 1, "there is one root more")
    expect(system["status"] == "rejected" and system["payload"] is None, "a request for the system's scope does not join")
    plans = {one["payload"]["plan"]["id"] for one in same}
    approved = f"{line} --plan {plans.pop()} --request first"
    done = routing.scud(approved)
    expect(not plans and done["status"] == "success" and done["target"]["environmentId"] == environment,
           "both have the same plan, and approving it installs the package")
    again = routing.scud(approved)
    expect(again["status"] == "unchanged" and again["payload"]["receipt"] == done["payload"]["receipt"],
           "the same request again has that answer")
    interrupted(routing, environment)
    lab.scud("remove ubuntu-24.04 --yes")
