"""Run the graphical M0 proof in a disposable Arch VM: python3 tests/display/run_display.py --work-dir DIR.

Uses existing tools only; no Scud command runs. Without --approval the run is a rehearsal. It prepares the pinned host
of tests/proof first, adds an X11 session to it, and seals that as a baseline of its own.
Needs what tests/proof/run_proof.py needs. Decision: docs/decisions/scud-display-001.md
"""

import argparse
import base64
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import random
import socket
import subprocess
import sys
import time

import graphics
import evidence
import run_proof
from run_proof import HOME, Stop, file_sha256, new_overlay, now, require

HERE = Path(__file__).resolve().parent
PROOF = Path(run_proof.__file__).parent
ISSUE = "https://api.github.com/repos/Astraive/Scud/issues/8"
MARKER = f"{HOME}/scud-lab-preserved/marker"
PRESERVED_ENTRY = f"{HOME}/.local/share/applications/scud-lab-preserved.desktop"
RESIDUAL = f"{HOME}/unrelated-residual"
# They belong to the display session, which has new ones after every start of the machine.
SESSION_FILES = {"/tmp/.X0-lock", "/tmp/.X11-unix/X0"}

# The unit is the only thing that starts X, and its name is what logind knows the session by.
UNIT = """[Unit]
Description=Disposable display session of the Scud lab
Wants=dbus.socket systemd-logind.service
After=dbus.socket systemd-logind.service systemd-user-sessions.service
ConditionPathExists=/dev/tty0
[Service]
User={account}
PAMName={name}
TTYPath=/dev/tty{terminal}
TTYReset=yes
TTYVHangup=yes
TTYVTDisallocate=yes
StandardInput=tty-fail
StandardOutput=journal
StandardError=journal
UtmpIdentifier=tty{terminal}
UtmpMode=user
Environment=XDG_SESSION_TYPE={protocol} XDG_SESSION_CLASS=user XDG_SEAT={seat} XDG_VTNR={terminal}
WorkingDirectory=~
ExecStartPre=+/usr/bin/chvt {terminal}
ExecStart=/usr/local/bin/{name}
[Install]
WantedBy=multi-user.target
"""
PAM = """auth required pam_unix.so
account required pam_unix.so
session required pam_unix.so
session required pam_systemd.so
"""
# The cookie is the whole grant. The guest has another host name, so the entry must not depend on that.
SESSION = """#!/bin/sh
set -e
umask 077
rm -f {grant}
touch {grant}
xauth -q -f {grant} add {display} . "$(mcookie)"
xauth -f {grant} nlist | sed 's/^..../ffff/' | xauth -q -f {grant} nmerge -
export XAUTHORITY={grant}
exec xinit /usr/bin/openbox --config-file /etc/scud-lab/openbox.xml -- /usr/bin/Xorg {display} vt{terminal} \\
    -keeptty -auth {grant} -nolisten tcp -s 0 -dpms -logfile /run/user/1100/scud-lab-xorg.log
"""
OPENBOX = """<?xml version="1.0"?>
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <focus><focusNew>yes</focusNew></focus>
  <desktops><number>1</number><popupTime>0</popupTime></desktops>
  <keyboard>
    <keybind key="A-F2"><action name="Execute"><command>/usr/local/bin/scud-lab-open</command></action></keybind>
    <keybind key="A-F4"><action name="Close"/></keybind>
  </keyboard>
</openbox_config>
"""
# What the key does: it opens the one exported entry as a desktop does, and nothing by its own command.
OPEN = """#!/bin/sh
exec gio launch "$HOME"/.local/share/applications/scud-lab-*-{desktop_file}
"""
ENTRY = "[Desktop Entry]\nType=Application\nName=Not from this run\nExec=/usr/bin/true\n"

LAUNCHERS = f"""sudo find {HOME}/.local/share/applications /usr/local/share/applications /usr/share/applications \\
  -name '*.desktop' -exec sha256sum {{}} + 2>/dev/null | sort -k 2 || true"""


class Machine(run_proof.Machine):
    """The same machine with a screen and a keyboard, which only QEMU's own control socket can use."""

    def __init__(self, work, overlay, session):
        self.work, self.session = work, session
        self.process = subprocess.Popen([
            "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "4", "-m", "6G",
            "-drive", f"file={overlay},if=virtio,format=qcow2",
            "-drive", f"file={work}/seed.img,if=virtio,format=raw,readonly=on",
            "-nic", f"user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:{run_proof.SSH_PORT}-:22",
            "-device", "virtio-rng-pci", "-display", "none", "-vga", "std", "-serial", f"file:{work}/serial.log",
            "-qmp", f"unix:{work}/qmp.sock,server=on,wait=off",
        ])
        try:
            self.wait_for_boot()
        except BaseException:
            self.kill()
            raise

    def control(self, command, **arguments):
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(str(self.work / "qmp.sock"))
            lines = connection.makefile("rw")
            lines.readline()
            for request in ({"execute": "qmp_capabilities"}, {"execute": command, "arguments": arguments}):
                lines.write(json.dumps(request) + "\n")
                lines.flush()
                while "event" in (answer := json.loads(lines.readline())):
                    pass
                if "error" in answer:
                    raise Stop(f"QEMU refused {command}: {answer['error']}")

    def press(self, *keys):
        self.control("send-key", keys=[{"type": "qcode", "data": key} for key in keys])

    def screen(self):
        path = self.work / "screen.ppm"
        self.control("screendump", filename=str(path))
        return graphics.picture(path.read_bytes())

    def in_session(self, script):
        """Looks at the display with the account's own grant."""
        return self.user(f"export DISPLAY={self.session['display']} XAUTHORITY={self.session['grant']}\n{script}")

    def login(self, session="$(loginctl show-seat seat0 -p ActiveSession --value)"):
        """What logind says about a login: by default the one that has the screen."""
        out = self.user(f"loginctl show-session {session} -p Name -p Type -p Class -p Seat -p VTNr -p Remote -p Active "
                        "-p Service || true")
        return dict(line.split("=", 1) for line in out.splitlines() if "=" in line)

    def wait_for_session(self):
        deadline = time.monotonic() + 90
        while True:
            problems = graphics.session_problems(self.login(), self.session)
            if not problems:
                ready = self.in_session("xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null || true")
                if "window id" in ready:
                    return
                problems = ["no window manager"]
            if time.monotonic() > deadline:
                print(self.operator(f"journalctl --no-pager -b -u {self.session['name']} | tail -n 60;"
                                    "sudo tail -n 60 /run/user/1100/scud-lab-xorg.log || true"))
                raise Stop("the display session did not start: " + "; ".join(problems))
            time.sleep(2)

    def windows(self):
        """A window can close between the list and the questions about it, so the list has to be the same afterwards."""
        def listed():
            return self.in_session("xprop -root _NET_CLIENT_LIST")

        for _ in range(10):
            before = listed()
            details = {one: self.in_session(f"{{ xprop -id {one} WM_NAME WM_CLASS _NET_WM_PID; xwininfo -id {one}; }} 2>&1 || true")
                       for one in graphics.windows(before, {})}
            if listed() == before:
                return graphics.windows(before, details)
        raise Stop("the list of windows does not come to rest")

    def process_facts(self, pid):
        out = self.operator(f"""test -d /proc/{int(pid)} || exit 0
            echo "mountNamespace=$(sudo readlink /proc/{int(pid)}/ns/mnt)"
            echo "executable=$(sudo readlink /proc/{int(pid)}/exe)"
            echo "root=$(sudo sed -n 's/^\\(ID\\|VERSION_ID\\)="\\?\\([^"]*\\)"\\?$/\\2/p' /proc/{int(pid)}/root/etc/os-release \\
              | sort -r | xargs)" """)
        return dict(line.split("=", 1) for line in out.splitlines())

    def launchers(self):
        rows = (line.split("  ", 1) for line in self.operator(LAUNCHERS).splitlines())
        return {path: digest for digest, path in rows}

    def resources(self):
        return {name: identity for name, identity in super().resources().items() if name not in SESSION_FILES}


def wait_for(condition, seconds):
    deadline = time.monotonic() + seconds
    while not condition() and time.monotonic() < deadline:
        time.sleep(1)


def steady(machine):
    """The screen once two looks in a row agree."""
    image = machine.screen()
    for _ in range(20):
        time.sleep(1)
        last, image = image, machine.screen()
        if image == last:
            return image
    raise Stop("the screen does not come to rest")


def prepare_display(work, display, base):
    """Add the session to the prepared host of the CLI run, then seal that disk too."""
    print("::group::Prepare the display session", flush=True)
    session = display["session"]
    reset = work / "display-reset.qcow2"
    new_overlay(reset, work / "reset.qcow2")
    machine = run_proof.Machine(work, reset)
    try:
        require(evidence.inventory_delta(base["inventory"], machine.inventory()), "the display starts from the CLI baseline")
        files = {f"/etc/systemd/system/{session['name']}.service": UNIT.format(**session),
                 f"/etc/pam.d/{session['name']}": PAM, "/etc/scud-lab/openbox.xml": OPENBOX,
                 f"/usr/local/bin/{session['name']}": SESSION.format(**session),
                 "/usr/local/bin/scud-lab-open": OPEN.format(desktop_file=display["application"]["desktopFile"])}
        print(machine.operator(f"sudo pacman -S --noconfirm --needed {' '.join(display['packages'])}"))
        for path, text in files.items():
            mode = "755" if path.startswith("/usr/local/bin") else "644"
            encoded = base64.b64encode(text.encode()).decode()
            machine.operator(f"echo {encoded} | base64 -d | sudo install -D -m {mode} /dev/stdin {path}")
        machine.operator(f"sudo systemctl enable {session['name']}.service")
        machine.user(f"mkdir -p $(dirname {PRESERVED_ENTRY}) && printf '{ENTRY}' > {PRESERVED_ENTRY}")
        inventory = machine.inventory()
        cutoff = now()
        packages = {line.split()[0]: line.split()[2] for line in inventory.splitlines()}
        delta = evidence.inventory_delta(base["inventory"], inventory)
        print("\n".join(delta))
    finally:
        machine.shut_down()
    reset.chmod(0o444)
    print("::endgroup::\n::group::Prepared inventory of the display host\n" + inventory + "::endgroup::", flush=True)
    return {
        "preparationCutoff": cutoff, "inventory": inventory, "inventorySha256": evidence.sha256(inventory),
        "resetSha256": file_sha256(reset),
        "tools": base["tools"] | {name: packages[name] for name in display["packages"]},
        "basePackagesChanged": [change for change in delta if ": absent ->" not in change],
    }


def calibrate(inventory):
    """The comparison itself, on this machine's own capture: order means nothing, one version stops the attribution."""
    rows = inventory.splitlines()
    random.Random(13).shuffle(rows)
    require(evidence.inventory_delta(inventory, "\n".join(rows)), "the captured rows in another order are no change")
    changed = "\n".join("zlib x86_64 0-0 dependency" if row.startswith("zlib ") else row for row in inventory.splitlines())
    guest = "bash amd64 1 installed\n"
    refused = graphics.guest_install_problems(inventory, changed, guest, guest + "app amd64 1 installed\n", ["app"])
    print("One version changed in a copy:", refused)
    require([] if len(refused) == 1 and "attribution stopped: zlib (x86_64)" in refused[0] else ["it was not noticed"],
            "a changed version names its package and stops the attribution")


def display_session(machine, record):
    """A login without a screen is never the session. The named one has a grant that can be reviewed."""
    headless = graphics.session_problems(machine.login("$XDG_SESSION_ID"), machine.session)
    print("The SSH login:", json.dumps(machine.login("$XDG_SESSION_ID")), "\nRefused because:", headless)
    require([] if graphics.result(headless, []) == "Not run" else ["it was accepted"],
            "a headless login is Not run, not a graphical result")
    machine.wait_for_session()
    record["session"] = machine.login()
    require(graphics.session_problems(record["session"], machine.session), "the named display session is there and has the screen")
    grant = machine.session["grant"]
    record["grant"] = {
        "file": machine.user(f"stat -c '%n %U %a' {grant}").strip(),
        "withoutIt": machine.user(f"env -u XAUTHORITY DISPLAY={machine.session['display']} xprop -root _NET_CLIENT_LIST 2>&1 "
                                  "|| true").strip().splitlines()[-1:],
        "server": machine.operator("ps -o user=,args= -C Xorg").strip(),
        "tcp": machine.operator("ss -Hltnp 'sport >= 6000 and sport <= 6063'").strip(),
    }
    print(json.dumps(record["grant"], indent=2))
    refused = any("unable to open display" in line for line in record["grant"]["withoutIt"])
    problems = [] if refused else ["a client without the grant can use the display"]
    if record["grant"]["file"] != f"{grant} {machine.session['account']} 600":
        problems.append("others can read the grant")
    if record["grant"]["tcp"]:
        problems.append("the display can be reached over the network")
    if not record["grant"]["server"].startswith(f"{machine.session['account']} "):
        problems.append("the display server has other rights than the account")
    require(problems, "only the account's own grant opens the display, and only on this machine")
    facts = machine.user("podman info --format '{{.Host.Security.Rootless}}'; sudo -n true 2>/dev/null && echo sudo || echo refused")
    require([] if facts.split() == ["true", "refused"] else [facts], "Podman is rootless and the account has no sudo")


def guest_sessions(machine, container_id):
    """The commands that Podman has in the guest, by ID. One that just ended can still be among them."""
    return set(json.loads(machine.user(f"podman inspect --format '{{{{json .ExecIDs}}}}' {container_id}")) or [])


def launch(machine, container_id, seconds=60):
    """Press the key of the session. Returns the windows and the commands of the guest that were not there before."""
    before, sessions = machine.windows(), guest_sessions(machine, container_id)
    started = machine.operator("date +%s").strip()
    machine.press("alt", "f2")
    wait_for(lambda: machine.windows().keys() - before.keys(), seconds)
    after = machine.windows()
    running = guest_sessions(machine, container_id) - sessions
    return {one: after[one] for one in after.keys() - before.keys()}, running, started


def exit_codes(machine, container_id, started, running):
    """What Podman recorded about the end of the commands that the launch started."""
    out = machine.user(f"podman events --stream=false --since {started} --filter container={container_id} "
                       "--filter event=exec_died --format json")
    ended = [json.loads(line) for line in out.splitlines()]
    print("Podman's record of the end:", json.dumps(ended))
    return [one.get("ContainerExitCode") for one in ended if one.get("Attributes", {}).get("execID") in running]


def observe(machine, display, target, container, record):
    """Launch, look, close, and look again. Then the same entry with nothing behind it."""
    application = display["application"]
    empty = steady(machine)
    require([] if not machine.windows() else ["there is one"], "the session has no window before the launch")
    new, running, started = launch(machine, container["id"])
    window = next(iter(new.values()), {})
    shown = steady(machine)
    changed = graphics.changed_pixels(empty, shown, window.get("area") or (0, 0, 0, 0))
    process = machine.process_facts(window["pid"]) if window.get("pid") else {}
    picture = graphics.png(shown)
    record |= {"window": new, "process": process, "changedPixels": changed, "container": container,
               "screen": {"size": shown[:2], "pngSha256": hashlib.sha256(picture).hexdigest()}}
    print(json.dumps(record["window"] | {"process": process, "changedPixels": changed}, indent=2))
    (machine.work / "window.png").write_bytes(picture)
    print("::group::The screen with the window, as base64 of a PNG\n" + base64.b64encode(picture).decode() + "\n::endgroup::")
    problems = graphics.window_problems(new, process, container, application, target["guest"]["release"], changed)
    require(problems, "the one new window belongs to the guest's application and is on the screen")

    machine.press("alt", "f4")
    wait_for(lambda: not machine.windows(), 30)
    wait_for(lambda: not machine.process_facts(window["pid"]), 30)
    closed = steady(machine)
    codes = exit_codes(machine, container["id"], started, running)
    left = graphics.changed_pixels(empty, closed, (0, 0, 0, 0))["outside"]
    record["close"] = {"exitCodes": codes, "pixelsLeft": left}
    require(graphics.close_problems(machine.windows(), bool(machine.process_facts(window["pid"])), codes, left),
            "it closed on request and ended with 0, and the screen is as before")

    # The boundary: the entry can still be found and started, and nothing opens.
    program = application["executable"]
    machine.user(f"podman exec --user root {container['id']} mv {program} {program}.away")
    entry = [path for path in machine.launchers() if path.startswith(HOME) and path.endswith(application["desktopFile"])]
    none, _, _ = launch(machine, container["id"], seconds=15)
    machine.user(f"podman exec --user root {container['id']} mv {program}.away {program}")
    refused = graphics.window_problems(none, {}, container, application, target["guest"]["release"], {"inside": 0})
    print("Registered:", entry, "\nRefused because:", refused)
    require([] if entry and refused and steady(machine) == empty else ["it was accepted"],
            "an entry that is registered and opens no window is no pass")


def graphical_proof(machine, display, target, allocation, run, prepared, reboot):
    names = {"container": f"scud-lab-{run['runId']}", "directory": f"{HOME}/scud-lab-{run['runId']}"}
    application, record = display["application"], {}
    native_before = machine.inventory()
    require(evidence.inventory_delta(prepared["inventory"], native_before), "the restored host has the prepared inventory")
    calibrate(native_before)
    display_session(machine, record)
    before, launchers = machine.resources(), machine.launchers()
    print("Launchers at baseline:", *sorted(launchers), sep="\n  ")

    machine.user(f"""mkdir {names['directory']} && echo 'remove this file' > {names['directory']}/disposable-marker
        cat > {names['directory']}/guest-sources.sh <<'GUEST'
{run_proof.GUEST_SOURCES.format(snapshot=target['guest']['packageSnapshot'])}
GUEST""")
    print("::group::Create the guest", flush=True)
    image = target["guest"]["image"]
    machine.user(f"for i in 1 2 3; do podman pull --quiet {image} && exit; sleep 20; done; exit 1")
    # The exported application is the only entry that this run adds.
    machine.user(f"distrobox create --yes --no-entry --name {names['container']} --image {image} "
                 f"--pre-init-hooks 'sh {names['directory']}/guest-sources.sh'")
    print(machine.user(f"distrobox enter --no-tty {names['container']} -- true 2>&1 | tail -n 20"), "::endgroup::", sep="\n")
    inspected = json.loads(machine.user(f"podman inspect {names['container']}"))[0]
    container_id = inspected["Id"]
    mounts = sorted({mount["Source"] for mount in inspected["Mounts"] if mount["Type"] == "bind"})
    require(evidence.allocation_problems(allocation, mounts), "the guest shares only the declared host paths")
    release, guest_before = run_proof.guest_query(machine, container_id)
    require([] if release == f"ubuntu {target['guest']['release']}" else [release], "the guest release is the pinned one")

    print("::group::Install the application in the guest", flush=True)
    install = f"--no-install-recommends install {application['package']}"
    simulated = machine.user(f"distrobox enter --no-tty {names['container']} -- apt-get --simulate {install}")
    planned = [line.split()[1] for line in simulated.splitlines() if line.startswith("Inst ")]
    print(machine.user(f"distrobox enter --no-tty {names['container']} -- sudo DEBIAN_FRONTEND=noninteractive apt-get --yes {install}"
                       " 2>&1 | tail -n 15"), "::endgroup::", sep="\n", flush=True)
    installed_at = now()
    native_after_install = machine.inventory()
    _, guest_after = run_proof.guest_query(machine, container_id)
    require(graphics.guest_install_problems(native_before, native_after_install, guest_before, guest_after, planned),
            f"only the guest gained {application['package']} and its {len(planned) - 1} planned dependencies")
    owners = machine.user(f"podman exec {container_id} dpkg-query -S {application['executable']} "
                          f"/usr/share/applications/{application['desktopFile']}").splitlines()

    machine.user(f"distrobox enter --no-tty {names['container']} -- distrobox-export --app {application['package']}")
    exported = {path: digest for path, digest in machine.launchers().items() if path not in launchers}
    entry = f"{HOME}/.local/share/applications/{names['container']}-{application['desktopFile']}"
    text = machine.user(f"cat {entry}")
    print("The exported entry:", text)
    commands = [line for line in text.splitlines() if line.startswith("Exec=")]
    linked = commands and all(names["container"] in line for line in commands) and set(exported) == {entry} and owners == [
        f"{application['package']}: {application['executable']}",
        f"{application['package']}: /usr/share/applications/{application['desktopFile']}"]
    require([] if linked else [json.dumps([sorted(exported), commands, owners])],
            "the one new launcher leads to the guest, whose package database owns the program and its entry")

    namespace = machine.process_facts(inspected["State"]["Pid"])["mountNamespace"]
    observe(machine, display, target, {"id": container_id, "mountNamespace": namespace, "owner": owners[0]}, record)

    # Before cleanup: account for everything that differs.
    during = machine.resources()
    volumes = [f"volume:{mount['Name']}" for mount in inspected["Mounts"] if mount["Type"] == "volume"]
    written = [pattern.format(container=names["container"]) for pattern in display["writes"]]
    changed = {name for name in during if during[name] != before.get(name)}
    files = {name for name in changed if any(fnmatch.fnmatchcase(name, f"{HOME}/{pattern}") for pattern in written)}
    owned = {f"container:{container_id}", f"image:sha256:{inspected['Image']}", *volumes, *files,
             *(name for name in during if f"{name}/".startswith(names["directory"] + "/"))}
    native_before_cleanup = machine.inventory()
    require(evidence.inventory_delta(native_before, native_before_cleanup), "native inventory before cleanup")
    print("Written by this run:", *sorted(name for name in owned if name.startswith("/")), sep="\n  ")
    require(evidence.cleanup_review(before, during, owned)["unownedChanges"], "every change so far belongs to this run")

    # Teardown by recorded identity only, first without the entry.
    machine.user(f"podman rm --force --volumes {container_id} && podman rmi {inspected['Image']} && rm -r {names['directory']}")
    machine = reboot()
    machine.wait_for_session()
    remaining = graphics.launcher_problems(launchers, machine.launchers(), owned)
    halfway = evidence.cleanup_review(before, machine.resources(), owned)
    print("In a fresh session, with the entry left:", remaining, json.dumps(halfway))
    require([] if remaining == [f"a launcher of this run is left: {entry}"] and halfway["verdict"] == "incomplete"
            else ["it was not reported"], "an entry of this run that is left is named and blocks the sign-off")
    paths = sorted(path for path in halfway["ownedRemaining"] if path.startswith("/"))
    unchanged = [path for path in paths if machine.resources().get(path) == during[path]]
    require(sorted(set(paths) - set(unchanged)), "the files to remove are still the ones that this run made")
    listed = "\n".join(sorted(paths, reverse=True))
    machine.user(f"while read -r path; do if test -d \"$path\"; then rmdir \"$path\"; else rm \"$path\"; fi; done <<'PATHS'\n{listed}\nPATHS")

    machine = reboot()
    machine.wait_for_session()
    native_final, final = machine.inventory(), evidence.cleanup_review(before, machine.resources(), owned)
    torn_down_at = now()
    print("In a fresh session, after cleanup:", json.dumps(final))
    require(graphics.launcher_problems(launchers, machine.launchers(), owned), "the launchers are the ones from before")
    require(evidence.inventory_delta(native_before, native_final), "native inventory after cleanup")
    require([] if final["verdict"] == "complete" else [json.dumps(final)], "only this run's resources are gone")

    machine.user(f"echo 'not from this run' > {RESIDUAL}")
    residual = evidence.cleanup_review(before, machine.resources(), owned)
    print("With an unrelated residual file:", json.dumps(residual))
    kept = machine.user(f"cat {RESIDUAL} {MARKER}").splitlines()
    require([] if residual["verdict"] == "review" and residual["unownedChanges"] == [RESIDUAL]
            and kept == ["not from this run", "keep this file"] else [json.dumps(residual)],
            "an unowned residual file asks for review and is kept")
    record |= {
        "containerName": names["container"], "imageId": inspected["Image"], "guestRelease": release,
        "entry": {"path": entry, "exec": commands}, "guestInventorySha256Before": evidence.sha256(guest_before),
        "guestDelta": evidence.inventory_delta(guest_before, guest_after),
        "nativeInventorySha256": {
            "beforeGuest": evidence.sha256(native_before), "afterInstall": evidence.sha256(native_after_install),
            "beforeCleanup": evidence.sha256(native_before_cleanup), "afterCleanup": evidence.sha256(native_final),
        },
        "launchers": {"before": len(launchers), "sha256": evidence.sha256(json.dumps(launchers, sort_keys=True))},
        "sharedPaths": mounts, "owned": sorted(owned), "installedAt": installed_at,
        "notTested": ["sound", "GPU acceleration", "Wayland", "a physical screen"],
    }
    teardown = {key: run[key] for key in evidence.IDENTITY} | {"verdict": final["verdict"], "tornDownAt": torn_down_at}
    return record, teardown


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--host-image", type=Path, required=True, help="signature-checked host image")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--approval", type=Path, help="issue comment JSON that approves this display target")
    args = parser.parse_args()

    base_text, display_text = (PROOF / "target.json").read_text(), (HERE / "display.json").read_text()
    target, display = json.loads(base_text), json.loads(display_text)
    display_id = evidence.sha256(display_text)
    allocation = json.loads((PROOF / "allocation-gui.json").read_text())
    print(f"Target ID of the display: {display_id}")
    approval, machines = {"status": "rehearsal", "baselineOwner": None}, []
    try:
        require(evidence.target_problems(target), "the target pins host and guest by digest")
        require([] if evidence.sha256(base_text) == display["baseTargetId"] else ["it is another one"],
                "the display belongs to the pinned host and guest")
        require(evidence.allocation_problems(allocation), "the allocation has a synthetic home and names its session")
        if args.approval:
            comment = json.loads(args.approval.read_text())
            require(graphics.approval_problems(comment, ISSUE, display_id, os.environ.get("GITHUB_REF")),
                    "an organization member's comment approves this display")
            approval = {
                "status": "approved", "approvedBy": comment["user"]["login"], "approvedAt": comment["created_at"],
                "approval": comment["html_url"], "approvalBodySha256": evidence.sha256(comment["body"]),
                "baselineOwner": evidence.approval_fields(comment)["Baseline owner"],
            }
        vendor = args.host_image.resolve()
        require([] if file_sha256(vendor) == target["host"]["imageSha256"] else ["digest mismatch"], "the host image")
        vendor.chmod(0o444)
        base = run_proof.prepare_reset(args.work_dir, target, vendor)
        require([] if base["inventorySha256"] == target["host"]["preparedInventorySha256"]
                else [f"measured {base['inventorySha256']}"], "the inventory of the CLI baseline is the pinned one")
        prepared = prepare_display(args.work_dir, display, base)
        require(prepared["basePackagesChanged"], "the display only added packages to it")
        require([] if prepared["inventorySha256"] == display["preparedInventorySha256"]
                else [f"measured {prepared['inventorySha256']}"], "the inventory with the display is the pinned one")

        overlay = args.work_dir / f"{args.run_id}.qcow2"
        run = {
            "runId": args.run_id, "nickname": "m0-gui", **approval, "targetId": display_id,
            "baseTargetId": display["baseTargetId"], "harnessRevision": os.environ["REVISION"],
            "resetSha256": prepared["resetSha256"], "baseResetSha256": base["resetSha256"],
            "overlayId": new_overlay(overlay, args.work_dir / "display-reset.qcow2"), "tools": prepared["tools"],
            "preparationCutoff": prepared["preparationCutoff"],
            "preparedInventorySha256": prepared["inventorySha256"], "startedAt": now(),
        }

        def boot():
            """The same disk in a new start of the machine, so nothing of the last session is left in memory."""
            if machines:
                machines.pop().shut_down()
            machines.append(Machine(args.work_dir, overlay, display["session"]))
            return machines[-1]

        record, teardown = graphical_proof(boot(), display, target, allocation, run, prepared, boot)
        machines.pop().shut_down()
        sealed = {"display-reset.qcow2": run["resetSha256"], "reset.qcow2": run["baseResetSha256"]}
        require([name for name, digest in sealed.items() if file_sha256(args.work_dir / name) != digest]
                + ([] if file_sha256(vendor) == target["host"]["imageSha256"] else ["the vendor image"]),
                "the sealed disks and the vendor image are unchanged")
        overlay.unlink()
        require(evidence.discharge_problems(run, teardown), "this run's own teardown receipt discharges it")
        print("Run record:", json.dumps({"run": run, "observations": record, "teardown": teardown}, indent=2), sep="\n")
        print(f"\nGraphical proof finished. Status: {approval['status']}. The CLI run, the gate and any Scud command: Not run.")
    except Stop as stop:
        print(f"STOP {stop}\nObservations after this point: Not run.", file=sys.stderr)
        return 1
    finally:
        for machine in machines:
            machine.kill()
    return 0


if __name__ == "__main__":
    sys.exit(main())
