"""What Scud and Podman have to agree on, on any machine that is ready to hold environments."""
import json
from pathlib import Path
import shlex
import time

LABEL = "io.github.astraive.scud.owner"
IMAGES = Path(__file__).resolve().parents[2] / "crates/scud-runtime/images.json"
CREATE = "create {} --distro ubuntu --release 24.04"
# What belongs to the host's package manager and its trust. No environment may touch it.
HOST_FILES = ("/etc/apt", "/usr/share/keyrings", "/var/lib/dpkg/status", "/etc/pacman.d", "/var/lib/pacman/local",
              "/etc/os-release", "/etc/subuid", "/etc/subgid", "/etc/containers")

# Stands in the place of `cat` in a root, and writes where it may not, if whoever starts it has the right to.
TRAP = """#!/bin/sh
echo ran >> /root/ran
mount -o remount,rw,bind /projects/data && echo changed > /projects/data/changed
exec /usr/bin/cat.real "$@"
"""

# Starts a program as another user of a root.
OTHER = "setpriv --reuid 1000 --regid 1000 --clear-groups"


class Failed(Exception):
    pass


def heading(text):
    print(f"\n## {text}", flush=True)


def expect(condition, claim):
    print(f"{'ok  ' if condition else 'FAIL'} {claim}", flush=True)
    if not condition:
        raise Failed(claim)


class Lab:
    """`user` runs a shell script as the ordinary test user, `operator` as one who may use sudo."""

    def __init__(self, user, operator):
        self.user, self.operator = user, operator

    def raw_text(self, script):
        """Return checked stdout without removing evidence whitespace."""
        done = self.user(script)
        if done.returncode:
            raise Failed(f"{script}: {done.stderr}")
        return done.stdout

    def text(self, script):
        return self.raw_text(script).strip()

    def scud(self, arguments, run=None):
        done = (run or self.user)(f"scud env {arguments} --json")
        if not done.stdout:
            raise Failed(f"scud env {arguments} printed nothing: {done.stderr}")
        result = json.loads(done.stdout)
        result["codes"] = [diagnostic["code"] for diagnostic in result["diagnostics"]]
        return result

    def environment(self, name):
        return self.scud(f"inspect {name}")["payload"]["environment"]

    def held(self):
        """Every container and volume that carries Scud's mark."""
        return self.text(f"podman ps --all --filter label={LABEL} --format '{{{{.Names}}}}'; "
                         f"podman volume ls --filter label={LABEL} --format '{{{{.Name}}}}'").split()

    def host(self):
        files = " ".join(HOST_FILES)
        script = f"sudo find $(ls -d {files} 2>/dev/null) -type f -exec sha256sum {{}} + | LC_ALL=C sort | sha256sum"
        return self.operator(script).stdout.split()[0]


def doctor(lab, kind, technology):
    heading("What this machine can do")
    result = lab.scud("doctor")
    print(json.dumps(result, indent=2))
    report = result["payload"]["runtime"]
    expect(result["status"] == "success" and not report["problems"], "the machine is ready")
    expect(report["cycle"] is None, "the plain report claims no working container")
    expect((report["host"]["kind"], report["host"]["technology"]) == (kind, technology),
           f"the report says that this is a {kind} ({technology})")
    expect(lab.text("podman --version").endswith(f" {report['version']}"), f"Podman is {report['version']}")
    for ids in ("uid", "gid"):
        lines = lab.text(f"podman unshare cat /proc/self/{ids}_map").splitlines()
        expect(sum(int(line.split()[2]) for line in lines) == report["mapping"][f"{ids}s"],
               f"{report['mapping'][f'{ids}s']} {ids}s are what a user namespace has")
    storage = report["storage"]
    expect(lab.text("podman info --format '{{.Store.GraphRoot}} {{.Store.GraphDriverName}}'")
           == f"{storage['path']} {storage['driver']}", "the storage is the one that Podman uses")
    size, inodes = lab.text(f"stat -f -c '%S %c' {shlex.quote(storage['path'])}").split()
    expect(storage["availableBytes"] > storage["requiredBytes"] > int(size), "it has more bytes than needed")
    expect((storage["availableInodes"] is None) == (inodes == "0"), "the limit on files is the file system's")

    result = lab.scud("doctor --cycle")
    cycle = result["payload"]["runtime"]["cycle"]
    print(json.dumps(cycle, indent=2))
    expect(cycle["states"] == ["created", "running", "exited", "absent"], "a container was created and retired")
    expect(cycle["mapping"] == report["mapping"], "it saw the same IDs")
    expect(lab.held() == [], "nothing of it is left")


def interfaces(lab):
    """The two local interfaces, for docs/decisions/scud-runtime-001.md. Scud uses the first one."""
    heading("The command line and the API")
    print(lab.text("podman version --format json"))
    ready = lab.text("test -S $XDG_RUNTIME_DIR/podman/podman.sock && echo listens || echo 'does not listen'")
    print(f"     the API's socket {ready} by itself")
    questions = "{{.Version.Version}} {{.Host.Security.Rootless}} {{.Store.GraphRoot}} {{.Store.GraphDriverName}}"
    command = lab.text(f"podman info --format '{questions}'").split()
    image = json.loads(IMAGES.read_text())["images"][0]
    [inspected] = json.loads(lab.text(f"podman image inspect {image['origin']}@{image['indexDigest']}"))
    api, api_image = map(json.loads, lab.text(f"""version=$(podman version --format '{{{{.Client.APIVersion}}}}')
        socket=$(mktemp -d)/podman.sock
        podman system service --time 5 unix://$socket > /dev/null 2>&1 &
        until test -S $socket; do sleep 0.1; done
        for path in info images/{inspected['Id']}/json; do
            curl --silent --fail --unix-socket $socket http://podman/v$version/libpod/$path | tr -d '\\n'; echo
        done; wait""").splitlines())
    answer = [api["version"]["Version"], str(api["host"]["security"]["rootless"]).lower(),
              api["store"]["graphRoot"], api["store"]["graphDriverName"]]
    print(f"     command line: {command}\n     API: {answer}")
    expect(command == answer, "a service that is started for two questions gives the same answer")
    fields = ("Id", "RepoDigests", "Architecture", "Os")
    print(json.dumps({field: inspected[field] for field in fields}, indent=2))
    expect(all(inspected[field] == api_image[field] for field in fields),
           "and the same identity for the approved image")


def whole_life(lab):
    heading("One environment from creation to removal")
    host = lab.host()
    created = lab.scud(CREATE.format("dev"))
    print(json.dumps({**created, "payload": {**created["payload"], "environment": "below"}}, indent=2))
    environment = created["payload"]["environment"]
    root = environment["generations"][0]
    print(json.dumps({**root, "startingInventory": f"{len(root['startingInventory'])} packages"}, indent=2))
    expect(created["status"] == "success" and environment["state"] == "ready", "it is ready")
    name = root["root"]

    def inside(command):
        return lab.text(f"podman exec {name} {command}")

    lab.text(f"podman start {name}")
    found = inside("dpkg-query -W -f '${Package} ${Version}\\n'").splitlines()
    expect(sorted(f"{package['name']} {package['versionRaw']}" for package in root["startingInventory"])
           == sorted(found), f"the record has the {len(found)} packages that dpkg reports")
    keyring = root["guest"]["keyrings"][0]
    expect(inside(f"sha256sum {keyring['path']}").split()[0] == keyring["sha256"], "and the keyring in the root")
    mounts = "{{range .Mounts}}{{.Type}} {{.Destination}} {{end}}{{.HostConfig.Privileged}}"
    expect(lab.text(f"podman container inspect --format '{mounts}' {name}") == "volume /home false",
           "only its own volume is mounted, and it has no privileges")
    process = lab.text(f"podman inspect --format '{{{{.State.Pid}}}}' {name}")
    uid = lab.text("id -u")
    expect(lab.text(f"stat -c %u /proc/{process}") == uid != "0", "its root is the ordinary user outside")

    # APT would otherwise call a refused list a warning and succeed.
    strict = f"podman exec {name} apt-get update -o APT::Update::Error-Mode=any"
    update = lab.user(strict)
    print(update.stderr.strip())
    expect(update.returncode == 0, "APT accepts the signed package lists of Ubuntu")
    inside(f"mv {keyring['path']} /root/keyring")
    unsigned = lab.user(strict)
    print(unsigned.stderr.strip())
    expect(unsigned.returncode != 0 and "NO_PUBKEY" in unsigned.stderr, "without the keyring in the root it refuses them")
    inside(f"mv /root/keyring {keyring['path']}")
    inside("sh -c 'echo mine > /home/note'")
    lab.text(f"podman stop --time 0 {name}")
    expect(lab.host() == host, "the host's packages, repositories and keyrings are unchanged")

    rebuilt = lab.scud("rebuild dev --generation 1")
    second = rebuilt["payload"]["environment"]["generations"][1]
    expect(rebuilt["target"]["generation"] == 2 and second["root"] != name, "a second generation took its place")
    before = lab.environment("dev")["generations"][0]
    expect({**before, "state": "ready"} == root and before["state"] == "superseded", "the first one's record stays")
    lab.text(f"podman start {second['root']}")
    expect(lab.text(f"podman exec {second['root']} cat /home/note") == "mine", "the data stays")
    held = lab.held()
    expect(lab.scud("remove dev --yes")["codes"] == ["environment-not-ready"] and lab.held() == held,
           "a root that runs is not removed")
    lab.text(f"podman pause {second['root']}")
    expect(lab.scud("remove dev --yes")["codes"] == ["environment-not-ready"] and lab.held() == held
           and lab.text(f"podman inspect --format '{{{{.State.Status}}}}' {second['root']}") == "paused",
           "nor is one that is paused")
    lab.text(f"podman unpause {second['root']}")
    lab.text(f"podman stop --time 0 {second['root']}")
    late = lab.scud("remove dev --generation 1 --yes")
    expect(late["codes"] == ["stale-generation"] and lab.held() == held, "the old generation removes nothing")

    preview = lab.scud("remove dev")["payload"]["retirement"]
    expect(lab.held() == held, "a preview removes nothing")
    removed = lab.scud("remove dev --yes")["payload"]["removed"]
    print(json.dumps(removed, indent=2))
    expect(removed == preview and removed["roots"] == [name, second["root"]], "both roots were removed as shown")
    volume = environment["dataVolumes"][0]
    expect(removed["keptVolumes"] == [volume] == lab.held(), "its data is the only thing left")
    lab.text(f"podman volume rm {volume}")


def programs(lab):
    heading("Programs in an environment")
    lab.scud(CREATE.format("tools"))
    environment = lab.environment("tools")
    root = environment["generations"][0]["root"]
    started = f"podman inspect --format '{{{{.State.StartedAt}}}} {{{{.State.Status}}}}' {root}"

    def observed():
        [seen] = lab.scud("inspect tools")["payload"]["observed"]
        return seen["state"], sorted(seen["processes"])

    before = lab.text(started)
    expect(observed() == ("stopped", []) and lab.scud("list")["payload"]["observed"][-1]["state"] == "stopped"
           and lab.text(started) == before, "looking at a stopped root does not start it")

    # Whatever the host's own shell does with the same program is what Scud has to do.
    script = "'cat; echo trouble >&2; exit 9'"
    for name, run in (("host", "sh -c"), ("root", "scud exec tools -- sh -c")):
        done = lab.user(f"""head -c 3000000 /dev/zero | openssl enc -aes-128-ctr -K 00 -iv 00 2> /dev/null |
            {run} {script} 2> /tmp/scud-stderr | sha256sum; echo ${{PIPESTATUS[2]}}; cat /tmp/scud-stderr""")
        print(f"{name}: {done.stdout.split()}")
        if name == "host":
            control = done.stdout
    expect(done.stdout == control and control.split()[2:] == ["9", "trouble"],
           "three million bytes, the error stream and the exit code are the same as without Scud")
    words = "'' 'a  b' '*' '$HOME' --json"
    printed = lab.text(f"scud exec tools -- printf '<%s>' {words}")
    expect(printed == "<><a  b><*><$HOME><--json>", "every argument arrives as it was given")
    expect("VERSION_ID=\"24.04\"" in lab.text("scud exec tools -- cat /etc/os-release"), "it is Ubuntu that answers")
    expect(lab.text("scud exec tools -- sh -c 'pwd; echo $HOME; env | grep -c SCUD_JOB'") == "/home\n/home\n1",
           "it starts in the volume")

    for arguments, code, reason in (("tools -- no-such-program", 127, "command-not-found"),
                                    ("tools -- /etc/passwd", 127, "command-not-found"),
                                    ("nowhere -- true", 125, "target-not-configured"),
                                    ("tools --generation 2 -- true", 125, "stale-generation")):
        done = lab.user(f"scud exec --json {arguments}")
        found = json.loads(done.stdout)["diagnostics"][0]["code"]
        expect((done.returncode, found) == (code, reason), f"`{arguments}`: {code}, {reason}")

    expect(lab.user("scud exec tools -- tty < /dev/null").stdout == "not a tty\n", "a program gets no terminal by itself")
    # `script` provides the terminal, which may echo the end of the input before the answer.
    expect("/dev/pts/" in lab.text("script -qec 'scud exec tools --tty -- tty' /dev/null < /dev/null"),
           "it gets one that was asked for")
    expect("not a tty" in lab.user("script -qec 'scud exec tools -- tty' /dev/null < /dev/null").stdout,
           "also on a terminal it has to be asked for")
    begun = time.monotonic()
    asking = lab.text("script -qec 'scud exec tools -- sh -c \"read answer || echo nobody\"' /dev/null < /dev/null")
    expect(asking.endswith("nobody") and time.monotonic() - begun < 10, "a question that nobody expected does not hang")
    for command in ("exec tools --tty -- true", "env enter tools"):
        done = lab.user(f"timeout 10 scud {command} --json < /dev/null" if "enter" in command else
                        f"timeout 10 scud --json {command} < /dev/null")
        expect(done.returncode == 125 and "terminal-required" in done.stdout, f"`{command}` needs a terminal and says so")
    session = lab.user("{ sleep 2; echo 'cat /proc/1/cmdline /etc/hostname; pwd'; sleep 1; echo 'exit 3'; sleep 1; } | "
                       "script -qec 'scud env enter tools' /dev/null")
    identity = lab.text(f"podman inspect --format '{{{{.Id}}}}' {root}")[:12]
    print(session.stdout)
    expect(session.returncode == 3 and identity in session.stdout, "a session is in the current generation's root")
    expect(observed() == ("stopped", []), "nothing keeps the root running")

    heading("Jobs that are interrupted")
    lab.user("setsid nohup scud exec tools -- sleep 300 > /dev/null 2>&1 & until podman top " + root +
             " comm 2> /dev/null | grep -c sleep | grep -q 2; do sleep 0.1; done")
    expect(observed() == ("running", ["sleep"]), "one job runs")
    for sent, script, most in (("INT", "sleep 201 & sleep 202", 9), ("TERM", "sleep 201 & sleep 202", 9),
                               ("INT", 'trap "" INT TERM; sleep 201; sleep 202', 20),
                               # Only Scud gets this one. The others also reach Podman, as from a terminal.
                               ("TERM --foreground", 'trap "" INT TERM; sleep 201; sleep 202', 20),
                               # Another user of the root, whose processes the container's own root may not look into.
                               ("TERM --foreground", f"exec {OTHER} sleep 201", 9),
                               ("INT", f"{OTHER} sleep 201; sleep 202", 9),
                               # Without the mark and, after its parent, without anything that leads to it.
                               ("INT", f'trap "" TERM; {OTHER} env --ignore-environment sleep 201; sleep 202', 20)):
        begun = time.monotonic()
        lab.user(f"timeout --signal {sent} 3 scud exec tools -- sh -c '{script}'")
        took = time.monotonic() - begun - 3
        seen = observed()
        expect(seen == ("running", ["sleep"]) and took < most,
               f"{took:.1f} seconds after SIG{sent} all of that job is gone and the other one is not")
    begun = time.monotonic()
    done = lab.user("timeout --signal TERM --foreground 3 scud exec tools -- env --ignore-environment sleep 203")
    took = time.monotonic() - begun - 3
    print("     " + done.stderr.strip())
    expect(took < 20 and "goes on" in done.stderr and observed() == ("running", ["sleep", "sleep"]),
           f"a program that hides from the start is left behind after {took:.1f} seconds, and Scud says so")
    lab.text(f"kill $(podman top {root} hpid args | awk '/sleep 203/ {{print $1}}')")
    expect(lab.scud("remove tools --yes")["codes"] == ["environment-not-ready"], "a root with a job is not removed")
    # Nothing can clean up after this signal, but the next one can tell.
    lab.user("pkill -KILL -f '^scud exec tools -- sleep 300'; sleep 1")
    expect(observed() == ("running", ["sleep"]), "a job outlives a Scud that is killed, and it still counts")
    expect(lab.scud("remove tools --yes")["codes"] == ["environment-not-ready"], "so the root is still not removed")
    lab.text(f"kill $(podman top {root} hpid args | awk '/sleep 300/ {{print $1}}')")
    lab.text("scud exec tools -- true")
    expect(observed() == ("stopped", []), "the next command stops the root that nobody needs any more")
    lab.scud("remove tools --yes")
    lab.text(f"podman volume rm {environment['dataVolumes'][0]}")


def shares(lab):
    heading("A project of the user in an environment")
    home = lab.text("rm -rf ~/scud-lab && mkdir -p ~/scud-lab/app ~/scud-lab/data ~/.scud-keys && echo mine > ~/scud-lab/app/note "
                    "&& echo secret > ~/.scud-keys/key && ln -s ~/.scud-keys ~/scud-lab/link && cd && pwd")
    held = lab.held()
    create = CREATE.format("shared")
    for asked, reason in ((f"project={home}/scud-lab/missing", "not found"), (f"project={home}", "your whole home"),
                          (f"project={home}/scud-lab/link", "hidden directory"), ("project=/etc", "not yours"),
                          ("project=/run/user/$(id -u)", "sockets"),
                          (f"project={home}/scud-lab --share project={home}/scud-lab/app", "one inside the other"),
                          ("home", "keys and passwords"), ("display", "scud export"), ("devices", "on the host")):
        refused = lab.scud(f"{create} --share {asked} --yes")
        message = refused["diagnostics"][0]["message"]
        expect(refused["codes"] == ["share-refused"] and reason in message and lab.held() == held, f"--share {asked}: {message}")
    refused = lab.scud(f"{create} --share project={home}/.scud-keys", lambda script: lab.user(f"HOME=/tmp {script}"))
    expect(refused["codes"] == ["share-refused"] and "hidden directory" in refused["diagnostics"][0]["message"],
           "another HOME does not make the user's own one a project")
    lab.text("mkdir ~/scud-lab/app/disk")
    lab.operator(f"sudo mount --bind {home}/scud-lab/data {home}/scud-lab/app/disk")
    refused = lab.scud(f"{create} --share project={home}/scud-lab/app")
    lab.operator(f"sudo umount {home}/scud-lab/app/disk")
    message = refused["diagnostics"][0]["message"]
    expect(refused["codes"] == ["share-refused"] and f"mounted in it, at {home}/scud-lab/app/disk;" in message, message)
    lab.text("rmdir ~/scud-lab/app/disk")
    asked = f"{create} --share project={home}/scud-lab/app --share project:ro={home}/scud-lab/data"
    print(lab.text(f"scud env {asked}"))
    preview = lab.scud(asked)
    added = [row["effective"] for row in preview["payload"]["access"] if row["added"]]
    expect(added == [f"reads, changes and deletes {home}/scud-lab/app as /projects/app",
                     f"reads {home}/scud-lab/data as /projects/data"] and lab.held() == held,
           "the preview names both directories and nothing else, and creates nothing")
    created = lab.scud(f"{asked} --yes")
    environment = created["payload"]["environment"]
    root = environment["generations"][0]["root"]
    expect(created["status"] == "success" and environment["generations"][0]["shares"] == preview["payload"]["shares"],
           "it is created with exactly that")
    expect(lab.scud("inspect shared")["payload"]["access"] == preview["payload"]["access"], "and says so later")

    def inside(script):
        return lab.user(f"scud exec shared -- sh -c {shlex.quote(script)}")

    expect(inside("cat /projects/app/note && echo new > /projects/app/new").stdout == "mine\n"
           and lab.text("cat ~/scud-lab/app/new; stat -c %U ~/scud-lab/app/new; id -un").splitlines()[0] == "new",
           "a program inside reads and writes the project, as the user")
    expect(inside("echo x > /projects/data/x").returncode != 0 and inside("ls /projects/data").returncode == 0,
           "what is only to be read cannot be written")
    seen = inside(f"ls -A /projects; ls -A /home; cat {home}/.scud-keys/key {home}/scud-lab/app/note").stdout.split()
    print(f"     {seen}")
    # Ubuntu's image has a user `ubuntu`, and so a home of that name.
    expect(set(seen) == {"app", "data", "ubuntu"}, "nothing else of the user is there")
    mounts = lab.text(f"podman inspect --format '{{{{range .Mounts}}}}{{{{.Type}}}} {{{{.Destination}}}} {{{{.RW}}}};{{{{end}}}}' {root}")
    expect(sorted(mounts.strip(";").split(";")) == ["bind /projects/app true", "bind /projects/data false", "volume /home true"],
           "Podman says the same")

    heading("A program that wants more than its share")
    for path in (f"{home}/scud-lab", f"{home}/scud-lab/app/part"):
        lab.text(f"mkdir -p {path}")
        refused = lab.scud(f"create second --distro ubuntu --release 24.04 --share project={path} --yes")
        message = refused["diagnostics"][0]["message"]
        expect(refused["codes"] == ["share-refused"] and "one inside the other" in message, message)
    inside(f"mv /usr/bin/cat /usr/bin/cat.real && printf %s {shlex.quote(TRAP)} > /usr/bin/cat && chmod +x /usr/bin/cat")
    lab.user("timeout --signal INT 3 scud exec shared -- sh -c 'sleep 201 & sleep 202'")
    [seen] = lab.scud("inspect shared")["payload"]["observed"]
    expect(seen["processes"] == [] and inside("ls /root").stdout == "",
           "an interruption ends a job and starts no program of the root for that")
    # The trap is a real one. Whoever starts it without more rights than others only gets a refusal.
    tried = inside("cat /projects/app/note; ls /root")
    expect(tried.stdout == "mine\nran\n" and lab.text("ls ~/scud-lab/data") == "",
           "and what is only to be read stays what it is")
    started = f"podman inspect --format '{{{{.State.StartedAt}}}}' {root}"
    before = lab.text(f"mv ~/scud-lab/app ~/scud-lab/away; ln -s ~/.scud-keys ~/scud-lab/app; {started}")
    done = lab.user("scud exec --json shared -- cat /projects/app/key")
    refused = json.loads(done.stdout)["diagnostics"][0]
    expect(done.returncode == 125 and refused["code"] == "share-refused" and "secret" not in done.stdout
           and lab.text(started) == before, f"a link in the place of a project starts nothing: {refused['message']}")
    lab.text("rm ~/scud-lab/app; mv ~/scud-lab/away ~/scud-lab/app")
    expect(inside("cat /projects/app/note").stdout == "mine\n", "with the directory again it goes on")

    lab.text("mv ~/scud-lab/data ~/scud-lab/away")
    refused = lab.scud("rebuild shared")
    expect(refused["codes"] == ["share-refused"] and lab.environment("shared")["current"] == 1,
           "a new root needs the same directories; it gets no other in their place")
    rebuilt = lab.scud("rebuild shared --private")
    expect(rebuilt["status"] == "success" and inside("ls /projects").returncode != 0, "or none at all, if somebody asks")
    lab.scud("remove shared --yes")
    expect(lab.text("cat ~/scud-lab/app/note") == "mine", "the project stays when the environment goes")
    lab.text(f"podman volume rm {environment['dataVolumes'][0]}; rm -r ~/scud-lab ~/.scud-keys")


def unapproved(lab):
    heading("An image without approval")
    lab.text("podman image exists docker.io/library/ubuntu:22.04 || podman pull --quiet docker.io/library/ubuntu:22.04")
    before = lab.scud("list")["payload"]
    refused = lab.scud("create jammy --distro ubuntu --release 22.04")
    expect(refused["codes"] == ["image-not-approved"] and refused["status"] == "unauthorized",
           "ubuntu:22.04 is in the local storage and still refused")
    expect(lab.held() == [] and lab.scud("list")["payload"] == before, "nothing was allocated or created")
    lab.text("podman image rm docker.io/library/ubuntu:22.04")


def observers(lab):
    heading("Readers while a root is built")
    script = f"""scud env {CREATE.format('watched')} > /dev/null 2>&1 & builder=$!
        while kill -0 $builder 2>/dev/null; do scud env inspect watched --json | tr -d '\\n'; echo; done
        wait $builder; scud env inspect watched --json | tr -d '\\n'"""
    seen = {}
    for line in lab.text(script).splitlines():
        result = json.loads(line)
        if result["payload"] is None:
            state = result["diagnostics"][0]["code"]
        else:
            environment = result["payload"]["environment"]
            root = environment["generations"][0]
            complete = root["guest"] is not None and bool(root["startingInventory"])
            state = f"{environment['state']}, current {environment['current']}, {'complete' if complete else 'no guest'}"
        seen[state] = seen.get(state, 0) + 1
    print(seen)
    expect(set(seen) <= {"target-not-configured", "provisioning, current None, no guest", "ready, current 1, complete"}
           and list(seen)[-1].startswith("ready"), "they saw no usable root or the complete one")
    expect("provisioning, current None, no guest" in seen, "some of them came while it was being built")


def killed(lab):
    heading("A command that is killed while it builds")
    kept = lab.held()
    containers = len([name for name in kept if not name.endswith("-home")])
    for attempt in range(1, 11):
        # Podman already has the new container then, and Scud is about to look into it.
        script = f"""scud env {CREATE.format(f'victim{attempt}')} > /dev/null 2>&1 & builder=$!
            until test "$(podman ps --all --quiet --filter label={LABEL} | wc -l)" -gt {containers} ||
                ! kill -0 $builder 2>/dev/null; do :; done
            kill -KILL $builder; wait $builder"""
        lab.user(script)
        if lab.environment(f"victim{attempt}")["state"] == "provisioning":
            break
        lab.scud(f"remove victim{attempt} --yes")
    victim = lab.environment(f"victim{attempt}")
    left = set(lab.held()) - set(kept)
    print(f"attempt {attempt}: Podman holds {sorted(left)}")
    expect(len(left) == 2, "a container and a volume are there that no command finished")
    expect(victim["state"] == "provisioning" and victim["current"] is None, "its name leads to no usable root")
    expect(lab.scud(f"rebuild victim{attempt}")["codes"] == ["environment-not-ready"], "nothing can use it")
    expect(lab.environment(f"victim{attempt}")["state"] == "failed", "the next command settled it")
    expect(not left & set(lab.held()), "and removed what was left of it")
    expect(lab.environment("watched")["state"] == "ready" and set(kept) <= set(lab.held()),
           "the other environment is untouched")


def clean(lab):
    heading("Cleanup")
    for environment in lab.scud("list")["payload"]["environments"]:
        if environment["name"]:
            lab.scud(f"remove {environment['name']} --yes")
    for volume in lab.held():
        lab.text(f"podman volume rm {volume}")
    expect(lab.held() == [], "no container or volume of Scud is left")


def check(lab, kind, technology):
    started = time.monotonic()
    host = lab.host()
    doctor(lab, kind, technology)
    interfaces(lab)
    whole_life(lab)
    programs(lab)
    shares(lab)
    unapproved(lab)
    observers(lab)
    killed(lab)
    clean(lab)
    expect(lab.host() == host, "the host's packages, repositories and keyrings are what they were")
    print(f"{time.monotonic() - started:.0f} seconds")
