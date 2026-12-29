"""Commands and desktop entries of the host for the programs of two real roots, and who asked for the packages."""
import json
import shlex
import time

from lifecycle import CREATE, clean, expect, heading

# As the login shell of somebody who has set it up.
PATH = 'export PATH="$HOME/.local/bin:$PATH"; '
MARKER = "/etc/scud-marker"
JQ = "jq-ubuntu-24.04"
FEDORA = "create {} --distro fedora --release 45"
FEDORA_JQ = "jq-fedora-45"


class Host:
    def __init__(self, lab, native, names=("work", "play")):
        self.lab, self.native = lab, native
        self.roots, self.ids = {}, {}
        for name in names:
            self.create(name)

    def create(self, name, command=CREATE):
        self.lab.scud(command.format(name))
        environment = self.lab.environment(name)
        self.ids[name] = environment["environmentId"]
        self.roots[name] = max(environment["generations"], key=lambda one: one["generation"])["root"]
        # Only this file tells the two roots apart, whatever versions they have.
        self.inside(name, f"echo {name} > {MARKER}")
        self.scud(f"sources refresh --env {name}")

    def scud(self, arguments):
        done = self.lab.user(f"{PATH}scud {arguments} --json < /dev/null")
        result = json.loads(done.stdout)
        return {**result, "codes": [diagnostic["code"] for diagnostic in result["diagnostics"]]}

    def decide(self, arguments):
        """Approves exactly the plan that the preview showed."""
        shown = self.scud(f"{arguments} --dry-run")["payload"]
        plan = shown.get("plan") or shown["receipt"]["plan"]
        return self.scud(f"{arguments} --plan {plan['id']}")

    def change(self, arguments):
        result = self.decide(arguments)
        if result["status"] != "success":
            print(json.dumps(result, indent=2))
        expect(result["status"] == "success", f"`{arguments}` succeeds")
        return result

    def export(self, arguments):
        result = self.scud(f"export {arguments}")
        return result, result["payload"] and result["payload"]["change"]["export"]

    def exports(self, name=""):
        return self.scud(f"exports {name}")["payload"]["exports"]

    def inside(self, name, script, *, raw=False):
        """Asks the root without Scud, which leaves it as it was."""
        root = self.roots[name]
        read = self.lab.raw_text if raw else self.lab.text
        return read(f"podman start {root} > /dev/null && podman exec {root} sh -c {shlex.quote(script)}; "
                    f"code=$?; podman stop --time 0 {root} > /dev/null; exit $code")

    def run(self, script):
        """What somebody types into the shell of the host."""
        done = self.lab.user(PATH + script)
        return done.returncode, done.stdout, done.stderr

    def origin(self, command):
        """The marker of the root whose jq this is, or why there was none."""
        code, output, errors = self.run(f"{command} -R . {MARKER} < /dev/null")
        return json.loads(output) if code == 0 else (code, errors.strip())


def check_exports(lab, native):
    """`native` says whether the host is the Arch VM, where these tools may be installed too."""
    started = time.monotonic()
    if native:
        done = lab.operator("sudo pacman -S --noconfirm --needed jq desktop-file-utils glib2")
        expect(done.returncode == 0, "the host has its own jq")
    before = lab.host()
    host = Host(lab, native)
    commands(host)
    streams(host)
    idle(host)
    names(host)
    pending(host)
    desktop(host)
    intents(host)
    generations(host)
    removal(host)
    if native:
        native_requests(host)
    host_parts(host)
    expect(lab.host() == before, "the host's packages, repositories and keyrings are unchanged")
    for name in ("work", "play"):
        lab.scud(f"remove {name} --yes")
    gone(host)
    print(f"{time.monotonic() - started:.0f} seconds")


def gone(host):
    lab = host.lab
    expect(host.exports() == [], "an environment takes its exports along")
    # Relative, because the home directory may have `scud` in its own name.
    left = lab.text("cd ~/.local && find bin share/applications share/icons -type f 2> /dev/null; true")
    print("     left: " + " ".join(left.split()))
    expect(not any(name in left for name in ("scud", JQ, FEDORA_JQ)), "and none of their files is left")
    lab.text("rm -r ~/.local/share/scud/exports ~/.local/share/scud/intents.json")
    clean(lab)


def commands(host):
    heading("One command for each of two roots with the same package")
    own = host.run("command -v jq && jq --version")
    expect(own[0] == 0, f"the host has a jq: {' '.join(own[1].split())}")
    for name in ("work", "play"):
        host.change(f"install jq --env {name}")
    _, export = host.export("jq --env work")
    print(json.dumps(export, indent=2))
    print("     " + host.lab.text(f"cat ~/.local/bin/{JQ}").replace("\n", "\n     "))
    provider = export["provider"]
    expect((export["name"], provider["environmentId"], provider["generation"], provider["package"])
           == (JQ, host.ids["work"], 1, "jq"), "the record has the root, its generation and the package")
    taken, _ = host.export("jq --env play")
    expect(taken["codes"] == ["export-name-taken"], "the other root needs another name")
    host.export("jq --env play --as jq-play")
    expect((host.origin(JQ), host.origin("jq-play")) == ("work", "play"), "each command starts the jq of its own root")
    release = json.loads(host.run(f"{JQ} -R -s . /etc/os-release")[1])
    print("     " + release.splitlines()[0])
    expect('VERSION_ID="24.04"' in release and "ID=ubuntu" in release, "that root is Ubuntu 24.04")
    expect(host.run("command -v jq && jq --version") == own, "and `jq` is still the host's own")


def streams(host, jq=JQ):
    heading("Arguments, streams, exit codes and interruptions")
    words = ["", "a  b", "$(touch evil) `x`", "it's \"x\"", "--json", "two\nlines", "*"]
    line = " ".join(shlex.quote(word) for word in words)
    code, output, _ = host.run(f"{jq} -n -c '$ARGS.positional' --args -- {line} < /dev/null")
    print("     " + output.strip())
    expect(code == 0 and json.loads(output) == words, "every argument arrives as it is")
    script = "head -c 3000000 /dev/urandom | base64 -w 0 > /tmp/scud-in"
    host.lab.text(script)
    _, output, _ = host.run(f"{jq} -R -j . < /tmp/scud-in | cmp - /tmp/scud-in && echo same; rm /tmp/scud-in")
    expect(output == "same\n", "4 million bytes go in and come out")
    code, output, errors = host.run(f"""{jq} -n '"wrong\\n" | halt_error(7)' < /dev/null""")
    expect((code, output, errors) == (7, "", "wrong\n"), "the exit code and the errors are the program's own")
    began = time.monotonic()
    code, _, _ = host.run(f"sleep 6 | timeout --preserve-status --signal INT 3 {jq} .")
    took = time.monotonic() - began
    states = {one["state"] for one in host.lab.scud("list")["payload"]["observed"]}
    expect(code != 0 and took < 12 and states == {"stopped"}, f"SIGINT ends it with {code}, and its root is stopped again")


def idle(host):
    heading("Programs that need the same idle root at once")
    wrong = []
    for turn in range(20):
        said = host.run(f"""for one in 1 2 3 4 5; do
            {{ {JQ} -n $one < /dev/null 2>&1 || echo "code $?"; }} > /tmp/scud-$one & done; wait
            cat /tmp/scud-[12345]""")[1]
        states = {one["state"] for one in host.lab.scud("list")["payload"]["observed"]}
        if said.split() != ["1", "2", "3", "4", "5"] or states != {"stopped"}:
            wrong.append((turn, said, sorted(states)))
    print(f"     {wrong}")
    expect(wrong == [], "20 times five programs start in a root that was stopped, and it is stopped again")
    host.lab.text("rm /tmp/scud-[12345]")


def names(host):
    heading("Names that are not free")
    shadow, _ = host.export("jq --env work --as jq")
    expect(shadow["codes"] == ["export-would-shadow"], "the name of the host's own jq needs a decision")
    for turn in range(5):
        name = f"race-{turn}"
        text = host.run(f"""for name in work play; do
            scud export jq --env $name --as {name} --json < /dev/null > /tmp/scud-$name & done; wait
            jq -s -c '[.[] | [.status, .diagnostics[0].code]] | sort' /tmp/scud-work /tmp/scud-play""")[1]
        [export] = host.exports(name)
        winner = next(own for own, known in host.ids.items() if known == export["provider"]["environmentId"])
        expect(json.loads(text) == [["rejected", "export-name-taken"], ["success", None]]
               and host.origin(name) == winner, f"two claims at once: {winner} has {name}, and it starts there")
        host.scud(f"unexport {name}")
    same_name(host)
    installed = [{one["name"] for one in host.scud(f"list --env {name}")["payload"]["packages"]}
                 for name in ("work", "play")]
    expect(all("jq" in packages for packages in installed), "both roots still have their package")
    host.lab.text("rm /tmp/scud-work /tmp/scud-play")


def same_name(host):
    """Processes that make the same export, or take it back, at the same time."""
    wrong = []
    for turn in range(20):
        said = host.run("""for one in 1 2 3; do
            scud export jq --env work --as same --json < /dev/null > /tmp/scud-$one & done; wait
            jq -s -c '[.[] | [.payload.change.effect, .diagnostics[0].message]] | sort' /tmp/scud-[123]""")[1]
        [export] = host.exports("same")
        if [effect for effect, _ in json.loads(said)] != ["created", "unchanged", "unchanged"] or export["findings"]:
            wrong.append((turn, said, export["findings"]))
        host.run("""scud unexport same --json < /dev/null > /dev/null
            scud export jq --env work --as same --json < /dev/null > /dev/null &
            while kill -0 $! 2> /dev/null; do scud unexport same --json < /dev/null > /dev/null && break; done; wait""")
        is_file = host.run("test -e ~/.local/bin/same")[0] == 0
        known = [one for one in host.exports() if one["name"] == "same"]
        if is_file != bool(known) or any(one["findings"] for one in known):
            wrong.append((turn, is_file, known))
        host.scud("unexport same")
    print(f"     {wrong}")
    expect(wrong == [], "20 times three equal exports at once are one, and its file never stays without its record")
    host.lab.text("rm /tmp/scud-1 /tmp/scud-2 /tmp/scud-3")


def pending(host):
    heading("An installation whose export has to wait")
    host.lab.text("printf 'my own' > ~/.local/bin/greet")
    own = host.lab.text("stat -c '%i %Y %s' ~/.local/bin/greet; cat ~/.local/bin/greet")
    done = host.decide("install hello --env work --export --as greet")
    print(json.dumps({**done, "payload": {"exports": done["payload"]["exports"]}}, indent=2))
    expect((done["status"], done["codes"], done["payload"]["receipt"]["outcome"]["state"])
           == ("partial", ["export-pending"], "succeeded"), "it is installed, and only the export is open")
    count = len(host.scud("history")["payload"]["operations"])
    result, _ = host.export("hello --env work --as greet-2")
    expect(result["status"] == "success" and len(host.scud("history")["payload"]["operations"]) == count,
           "another name finishes it without another installation")
    expect(host.run("greet-2 < /dev/null")[1] == "Hello, world!\n", "it works")
    expect(host.lab.text("stat -c '%i %Y %s' ~/.local/bin/greet; cat ~/.local/bin/greet") == own,
           "the file that was there is the same file")


def desktop(host):
    heading("Desktop entries")
    host.change("install htop --env work")
    host.change("install htop --env play")
    made = {name: host.export(f"htop --desktop --env {name}")[1] for name in ("work", "play")}
    entry, icon = (file["path"] for file in made["work"]["files"])
    print("     " + host.lab.text(f"cat {entry}").replace("\n", "\n     "))
    expect(made["work"]["name"] != made["play"]["name"] and made["play"]["files"][1]["path"] == icon,
           "two roots have two entries, and one icon that both use")
    size = host.lab.text(f"file -b {icon}") if host.run("command -v file")[0] == 0 else ""
    expect(icon.endswith("/hicolor/128x128/apps/" + icon.rsplit("/", 1)[1]), f"the icon is in its place {size}")
    host.change("install micro --env work")
    editor, export = host.export("micro --desktop --env work")
    text = host.lab.text(f"cat {export['files'][0]['path']}")
    expect(editor["status"] == "success" and "-- %F" in text and "\nIcon=application-x-executable\n" in text,
           "an editor takes files, and has the theme's icon because its own is no PNG")
    taken_ids(host)
    if host.run("command -v desktop-file-validate")[0] == 0:
        paths = " ".join(one["files"][0]["path"] for one in (*made.values(), export))
        code, output, errors = host.run(f"desktop-file-validate {paths}")
        print(output + errors)
        expect(code == 0, "desktop-file-validate accepts them")
    if host.native:
        opened(host, export)
    host.scud(f"unexport {made['work']['name']}")
    expect(host.run(f"test -e {icon} && test ! -e {entry}")[0] == 0, "the other entry keeps the icon")
    other = made["play"]["files"][0]["path"]
    host.lab.text(f"echo 'Comment=my own words' >> {other}")
    retired = host.scud(f"unexport {made['play']['name']}")["payload"]["change"]
    expect(retired["keptFiles"] == [other], "an entry that somebody changed is reported and stays")
    host.lab.text(f"rm {other}")
    host.scud(f"unexport {export['name']}")


def taken_ids(host):
    """The entries of the system keep their IDs."""
    host.lab.text("""mkdir -p /tmp/scud-share/applications/kde
        touch /tmp/scud-share/applications/office-calc.desktop /tmp/scud-share/applications/kde/chess.desktop""")
    cases = [("office-calc", "XDG_DATA_DIRS=/usr/share:/tmp/scud-share"), ("kde-chess", "XDG_DATA_DIRS=/tmp/scud-share")]
    if host.native:
        # Without the variable, the directories of the specification count.
        own = "/usr/local/share/applications/own-tool.desktop"
        host.lab.operator(f"sudo mkdir -p /usr/local/share/applications && sudo touch {own}")
        cases.append(("own-tool", "env -u XDG_DATA_DIRS"))
    for name, variable in cases:
        line = f"{variable} scud export htop --desktop --env work --as {name} --override --json < /dev/null"
        result = json.loads(host.run(line)[1])
        expect([one["code"] for one in result["diagnostics"]] == ["export-would-shadow"],
               f"{name} belongs to an entry of the system: {result['diagnostics'][0]['message']}")
        expect(host.run(f"test ! -e ~/.local/share/applications/{name}.desktop")[0] == 0, "and nothing was written")
    host.lab.text("rm -r /tmp/scud-share")
    if host.native:
        host.lab.operator(f"sudo rm {own}")


def through_glib(host, export, file=""):
    """GLib, which most desktops use, reads the entry. The terminal is a script that writes down what it gets."""
    host.lab.text("""printf '#!/bin/sh\\nprintf "%%s\\\\n" "$@" > /tmp/scud-opened\\n' > ~/.local/bin/xdg-terminal-exec
        chmod +x ~/.local/bin/xdg-terminal-exec; echo x > '/tmp/a  b.txt'""")
    code, output, errors = host.run(f"gio launch {export['files'][0]['path']} {file}; sleep 1; cat /tmp/scud-opened")
    print("     " + (output + errors).replace("\n", "\n     "))
    host.lab.text("rm ~/.local/bin/xdg-terminal-exec /tmp/scud-opened '/tmp/a  b.txt'")
    expect(code == 0, "GLib starts the entry")
    return output.splitlines()


def opened(host, export):
    words = through_glib(host, export, "'/tmp/a  b.txt'")
    expect(words[-4:] == ["launch", export["id"], "--", "/tmp/a  b.txt"],
           "it starts exactly this export, with the file as one argument")
    default = "gio mime text/plain | head -1"
    host.lab.text("mkdir -p ~/.config && printf '[Default Applications]\\ntext/plain=own.desktop\\n' "
                  "> ~/.config/mimeapps.list && printf '[Desktop Entry]\\nType=Application\\nName=Own\\nExec=true\\n' "
                  "> ~/.local/share/applications/own.desktop")
    listed = host.run("gio mime text/plain")[1]
    before = host.run(default)[1]
    print("     " + listed.replace("\n", "\n     "))
    expect(f"{export['name']}.desktop" in listed and "own.desktop" in before, "it is offered, and is not the default")
    host.run(f"scud exports {export['name']} --default-for text/plain < /dev/null")
    expect(host.run(default)[1] == before, "nobody said yes, so the default stays")
    host.scud(f"exports {export['name']} --default-for text/plain --yes")
    expect(export["name"] in host.run(default)[1], "with a yes it is the default")
    host.scud(f"exports {export['name']}")
    # Another entry, and this one again. Retiring them brings the choice of before back.
    host.export("htop --desktop --env work --as scud-second")
    for name in ("scud-second", export["name"]):
        host.scud(f"exports {name} --default-for text/plain --yes")
        expect(name in host.run(default)[1], f"{name} is the default now")
    host.scud(f"unexport {export['name']}")
    expect("scud-second" in host.run(default)[1], "without the entry the choice of before is back")
    host.scud("unexport scud-second")
    expect(host.run(default)[1] == before, "and without both the user's own one")
    host.export("micro --desktop --env work")
    host.lab.text("rm ~/.config/mimeapps.list ~/.local/share/applications/own.desktop")


def retention(host, arguments):
    found = host.scud(f"why {arguments}")["payload"]["retention"]
    return found, [one["requester"] for one in found["intents"]]


def intents(host):
    heading("Who asked for a package")
    for requester in ("profile:web", "project:shop", "profile:web"):
        expect(host.decide(f"install jq --env work --for {requester}")["status"] == "unchanged",
               f"{requester} wants it too, and nothing is installed for that")
    found, requesters = retention(host, "jq --env work")
    print(json.dumps(found, indent=2))
    expect(requesters == ["manual", "profile:web", "project:shop"] and found["package"]["reason"] == "explicit",
           "one package has three requests, and APT's own reason beside them")
    expect(retention(host, "jq --env play")[1] == ["manual"], "the jq of the other root has its own")
    library, requesters = retention(host, "libjq1 --env work")
    real = host.inside("work", "apt-cache rdepends --installed libjq1 | sed -n 's/^  //p' | sort -u").split()
    direct = [one["name"] for one in library["requiredBy"] if one["needs"] == "libjq1"]
    expect(requesters == [] and library["reasons"] == ["required"] and direct == real == ["jq"],
           "a library stays because jq needs it, as APT says")
    host.scud("release jq --for project:shop --env work")
    expect(host.origin(JQ) == "work", "without one of the requests the command still works")
    blocked = host.scud("remove jq --env work --for manual --dry-run")
    expect(blocked["codes"] == ["plan-blocked"], "a removal has to wait for the last one")
    host.scud("release jq --for profile:web --env work")

    host.change("install ne --env play --for profile:web")
    host.inside("play", "DEBIAN_FRONTEND=noninteractive apt-get remove -y ne 2>&1")
    [*_, lost] = sorted(host.scud("list --env play")["payload"]["intents"], key=lambda one: one["missingSince"] or "")
    print(json.dumps(lost, indent=2))
    expect((lost["name"], lost["requester"]) == ("ne", "profile:web") and lost["missingSince"],
           "a package that somebody removed without Scud keeps its request, and is not installed again")
    host.scud("release ne --for profile:web --env play")


def generations(host):
    heading("Another root of the same environment")
    host.inside("work", "echo mine > /home/keep")
    host.create("work", "rebuild {}")
    code, reason = host.origin(JQ)
    print("     " + reason)
    expect(code == 125 and "export-disabled" in reason, "the new root has no jq, and no other one is started")
    host.change("install jq --env work")
    [export] = [one for one in host.exports() if one["name"] == JQ]
    expect(export["provider"]["generation"] == 2 and export["findings"] == [] and host.origin(JQ) == "work",
           "once it has one, the same command leads there")


def removal(host):
    heading("What a removal takes with it")
    shown = host.scud("remove jq --env play --dry-run")["payload"]
    print(json.dumps(shown["removal"], indent=2))
    expect([one["name"] for one in shown["removal"]["exports"]] == ["jq-play"], "the plan names its one command")
    [gone] = [one["id"] for one in host.exports() if one["name"] == "jq-play"]
    host.lab.text("cp ~/.local/bin/jq-play /tmp/scud-old")
    host.change("remove jq --env play")
    expect(host.run("command -v jq-play")[0] != 0, "it is gone")
    code, reason = host.origin("sh /tmp/scud-old")
    print("     " + reason)
    expect(code == 125 and gone in reason, "a copy of its file starts nothing, although two other jq are there")
    host.lab.text("rm /tmp/scud-old")
    expect(host.origin(JQ) == "work" and host.run("jq --version")[0] == 0, "those two still work")
    host.export("jq --env work --as jq-linked")
    host.lab.text("ln -sf /etc/os-release ~/.local/bin/jq-linked")
    [linked] = host.exports("jq-linked")
    [finding] = linked["findings"]
    expect((finding["code"], finding["repair"]) == ("unreadable-file", "scud unexport jq-linked"),
           "a file that somebody replaced with a link is reported")
    removed = host.change("remove jq --env work")["payload"]["exports"]
    gone = {one["export"]["name"]: one for one in removed if one["effect"] == "retired"}
    kept = [path.rsplit("/", 1)[1] for path in gone["jq-linked"]["keptFiles"]]
    expect((set(gone), kept) == ({JQ, "jq-linked"}, ["jq-linked"]), "both exports go with the package")
    # Its package is not in the new root, but nobody has removed it.
    [other] = host.exports("greet-2")
    expect(other["state"] == "disabled", "the export of another package stays")
    expect(host.run(f"test ! -e ~/.local/bin/{JQ} && test -L ~/.local/bin/jq-linked")[0] == 0,
           "the untouched file is gone, and the link stays")
    host.lab.text("rm ~/.local/bin/jq-linked")
    expect(host.inside("work", "cat /home/keep") == "mine", "the user's file in /home is still there")
    host.scud("unexport greet-2")
    host.lab.text("rm ~/.local/bin/greet")


def native_requests(host):
    heading("Requests for packages of the host")
    found, requesters = retention(host, "bash")
    listed = host.lab.text("LC_ALL=C pacman -Qi bash | sed -n '/^Required By/,/^Optional For/p' | sed '$d' "
                           "| cut -d: -f2-")
    direct = {one["name"] for one in found["requiredBy"] if one["needs"] == "bash"}
    expect(requesters == [] and direct == set(listed.split()) != set(),
           f"bash has no request, and pacman names the same {len(direct)} packages that need it")
    done = host.lab.operator("""plan=$(sudo scud install jq --for profile:web --dry-run --json | jq -r .payload.receipt.plan.id)
        sudo scud install jq --for profile:web --plan $plan --json""")
    expect(json.loads(done.stdout)["status"] == "unchanged", "a profile asks for the jq that the host has")
    found, requesters = retention(host, "jq")
    expect(requesters == ["profile:web"] and found["reasons"] == ["requested", "installed-outside"]
           and found["package"]["reason"] == "explicit", "that it was installed without Scud is still known")
    host.lab.operator("sudo scud release jq --for profile:web")
    expect(retention(host, "jq")[0]["reasons"] == ["installed-outside"], "so nothing gives it up afterwards")


def host_parts(host):
    heading("Parts of the host in an environment")
    for package in ("linux-image-generic", "grub-pc"):
        refused = host.scud(f"install {package} --env work --dry-run")
        state = host.lab.scud("list")["payload"]["observed"]
        expect(refused["codes"] == ["host-only"] and {one["state"] for one in state} == {"stopped"},
               f"{package} is refused, and no root was started for that")
    plan = host.scud("install jq --env work --dry-run")
    expect(plan["status"] == "success", "an ordinary program is planned")


def check_fedora_exports(lab, native):
    """The programs of a root whose packages RPM keeps, beside those of Ubuntu's root and the host."""
    started = time.monotonic()
    before = lab.host()
    host = Host(lab, native, names=("work",))
    host.create("fedora", FEDORA)
    fedora_command(host)
    streams(host, FEDORA_JQ)
    fedora_entries(host)
    fedora_alternatives(host)
    fedora_desktop(host)
    fedora_dependents(host)
    fedora_changes(host)
    expect(lab.host() == before, "the host's packages, repositories and keyrings are unchanged")
    for name in ("work", "fedora"):
        lab.scud(f"remove {name} --yes")
    gone(host)
    print(f"{time.monotonic() - started:.0f} seconds")


def fedora_command(host):
    heading("fedora: a command beside the ones of Ubuntu and the host")
    own = host.run("command -v jq && jq --version")
    expect(own[0] == 0, f"the host has a jq: {' '.join(own[1].split())}")
    for name in ("work", "fedora"):
        host.change(f"install jq --env {name}")
    _, export = host.export("jq --env fedora")
    print(json.dumps(export, indent=2))
    provider = export["provider"]
    version = host.inside("fedora", "rpm --query --queryformat '%{VERSION}-%{RELEASE}' jq")
    expect((export["name"], provider["environmentId"], provider["sourceId"], provider["package"], provider["arch"],
            provider["versionRaw"], provider["executable"])
           == (FEDORA_JQ, host.ids["fedora"], "fedora", "jq", "x86_64", version, "/usr/bin/jq"),
           f"the record has the root and the package {version} that RPM has")
    host.export("jq --env work")
    taken, _ = host.export(f"jq --env fedora --as {JQ}")
    expect(taken["codes"] == ["export-name-taken"], "Ubuntu's name is not free for it")
    expect((host.origin(FEDORA_JQ), host.origin(JQ)) == ("fedora", "work"), "each command starts the jq of its own root")
    release = json.loads(host.run(f"{FEDORA_JQ} -R -s . /etc/os-release")[1])
    print("     " + release.splitlines()[0])
    expect("\nID=fedora\n" in release and "\nVERSION_ID=45\n" in release, "that root is Fedora 45")
    expect(host.run("command -v jq && jq --version") == own, "and `jq` is still the host's own")


def fedora_entries(host):
    heading("fedora: what a package offers")
    none, _ = host.export("oniguruma --env fedora")
    expect(none["codes"] == ["no-entry-point"], "a library has no command")
    host.decide("install findutils --env fedora")
    several, _ = host.export("findutils --env fedora")
    listed = host.inside("fedora", "rpm --query --list findutils | sed -n 's|^/usr/bin/||p'").split()
    message = several["diagnostics"][0]["message"]
    print(f"     {message}")
    expect(several["codes"] == ["entry-point-ambiguous"] and len(listed) > 1 and all(name in message for name in listed),
           f"several are a question: {' '.join(listed)}")
    _, export = host.export("findutils --entry xargs --env fedora")
    said = host.run(f"printf 'a b' | {export['name']} -n 1 echo")
    expect(said == (0, "a\nb\n", ""), f"{export['name']} is the one that was named")
    host.scud(f"unexport {export['name']}")
    # A program that no package brought, in the place of one.
    host.inside("fedora", "printf '#!/bin/sh\necho other\n' > /usr/bin/oniguruma && chmod +x /usr/bin/oniguruma")
    none, _ = host.export("oniguruma --env fedora")
    expect(none["codes"] == ["no-entry-point"], "a file that RPM does not list is no command of the package")
    host.inside("fedora", "rm /usr/bin/oniguruma")


def fedora_alternatives(host):
    heading("fedora: a command that several packages share")
    programs = {}
    for name in ("nmap-ncat", "netcat"):
        host.change(f"install {name} --env fedora")
        listed = host.inside("fedora", f"rpm --query --list {name}").split()
        real = host.inside("fedora", f"rpm --query --list --noghost {name}").split()
        [programs[name]] = [path for path in real if path.startswith("/usr/bin/")]
        expect("/usr/bin/nc" in listed and "/usr/bin/nc" not in real,
               f"RPM names /usr/bin/nc for {name}, which installs {programs[name]}")
    result, export = host.export("nmap-ncat --env fedora")
    if result["status"] != "success":
        print(json.dumps(result, indent=2))
    expect(export["provider"]["executable"] == programs["nmap-ncat"], f"{export['name']} is the one that it installs")
    own = host.run(f"{export['name']} --version 2>&1")
    print(f"     {own[1].strip()}")
    for name, path in programs.items():
        host.inside("fedora", f"alternatives --set nc {path}")
        expect(host.inside("fedora", "readlink /usr/bin/nc; readlink -f /usr/bin/nc").split()
               == ["/etc/alternatives/nc", path], f"/usr/bin/nc leads to {path} now")
        for package in programs:
            refused, _ = host.export(f"{package} --entry nc --env fedora")
            expect(refused["codes"] == ["no-entry-point"], f"which is no command of {package}")
        expect(own[0] == 0 and "Ncat" in own[1] and host.run(f"{export['name']} --version 2>&1") == own,
               f"and {export['name']} starts what it did")
    host.scud(f"unexport {export['name']}")


def fedora_desktop(host):
    heading("fedora: a desktop entry")
    host.change("install htop --env fedora")
    pictures = host.inside("fedora", "rpm --query --list htop | grep -E '^/usr/share/(applications|icons|pixmaps)/.*[.]'")
    print("     " + pictures.replace("\n", "\n     "))
    result, export = host.export("htop --desktop --env fedora")
    if result["status"] != "success":
        print(json.dumps(result, indent=2))
    entry, *icons = (file["path"] for file in export["files"])
    text = host.lab.text(f"cat {entry}")
    print("     " + text.replace("\n", "\n     "))
    expect("Terminal=true" in text and export["id"] in text and "fedora" in text, "it names its environment and its export")
    icon = f"Icon={icons[0].rsplit('/', 1)[1].removesuffix('.png')}" if icons else "Icon=application-x-executable"
    expect(bool(icons) == (".png" in pictures) and f"\n{icon}\n" in text, "with the PNG of the package if it has one")
    if host.run("command -v desktop-file-validate")[0] == 0:
        code, output, errors = host.run(f"desktop-file-validate {entry}")
        expect(code == 0, f"desktop-file-validate accepts it {output}{errors}")
    if host.native:
        words = through_glib(host, export)
        expect(export["id"] in words and words[words.index(export["id"]) - 1] == "launch", "and exactly this export")
    host.scud(f"unexport {export['name']}")
    expect(all(host.run(f"test -e {file}")[0] != 0 for file in (entry, *icons)), "taking it back leaves none of its files")


def fedora_dependents(host):
    heading("fedora: what needs a package")
    # A package, a library with a file that others require by its path, and one with conditions on it.
    for name in ("oniguruma", "bash", "glibc", "filesystem"):
        found, requesters = retention(host, f"{name} --env fedora")
        direct = {one["name"] for one in found["requiredBy"] if one["needs"] == name}
        real = set(host.inside("fedora", "dnf5 --quiet --cacheonly repoquery --installed --queryformat '%{name}\n' "
                                         f"--whatrequires {name}").split()) - {name}
        print(f"     {name}: {len(direct)}; only Scud: {sorted(direct - real)}, only DNF: {sorted(real - direct)}")
        expect(requesters == [] and direct == real != set(), f"what needs {name} is what DNF says")
    found, requesters = retention(host, "jq --env fedora")
    expect(requesters == ["manual"] and found["package"]["reason"] == "explicit" and found["requiredBy"] == [],
           "jq was asked for, and nothing else needs it")
    blocked = host.scud("remove oniguruma --env fedora --dry-run")
    expect(blocked["codes"] == ["plan-blocked"], "DNF refuses the removal for the same reason")


def fedora_changes(host):
    heading("fedora: a rebuild and a removal")
    host.inside("fedora", "echo mine > /home/keep")
    host.create("fedora", "rebuild {}")
    code, reason = host.origin(FEDORA_JQ)
    print("     " + reason)
    expect(code == 125 and "export-disabled" in reason and host.origin(JQ) == "work",
           "the new root has no jq, and neither Ubuntu's nor the host's is started for it")
    host.change("install jq --env fedora")
    [export] = host.exports(FEDORA_JQ)
    expect(export["provider"]["generation"] == 2 and export["findings"] == [] and host.origin(FEDORA_JQ) == "fedora",
           "once it has one, the same command leads there")
    shown = host.scud("remove jq --env fedora --dry-run")["payload"]
    expect([one["name"] for one in shown["removal"]["exports"]] == [FEDORA_JQ], "the plan of a removal names the command")
    host.lab.text(f"cp ~/.local/bin/{FEDORA_JQ} /tmp/scud-old")
    host.change("remove jq --env fedora")
    code, reason = host.origin("sh /tmp/scud-old")
    print("     " + reason)
    host.lab.text("rm /tmp/scud-old")
    expect(host.run(f"command -v {FEDORA_JQ}")[0] != 0 and code == 125 and export["id"] in reason,
           "it is gone, and a copy of its file starts nothing")
    expect(host.origin(JQ) == "work" and host.run("jq --version")[0] == 0, "Ubuntu's and the host's still work")
    expect(host.inside("fedora", "cat /home/keep") == "mine", "the user's file in /home is still there")
