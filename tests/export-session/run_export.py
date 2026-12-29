"""Open desktop entries of `scud export` in a graphical session of a disposable Arch VM:

    python3 tests/export-session/run_export.py --work-dir DIR --host-image FILE --scud FILE

One program needs a terminal, and one opens a window of its own on the display that the export got.

It is a test of Scud itself. It is not the graphical M0 proof, which needs an approval and uses existing tools only. The
host and the session are those of tests/proof and tests/display, whose pins this file reads and never changes. What is
added to them is in session.json. Needs QEMU with KVM, cloud-localds and ssh.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / name) for name in ("display", "proof", "foreign-root")]
import evidence  # noqa: E402
from exports import Host  # noqa: E402
import graphics  # noqa: E402
from lifecycle import Failed, Lab, clean  # noqa: E402
from run_display import (HOME, PRESERVED_ENTRY, Machine, Stop, display_session, exit_codes, new_overlay,  # noqa: E402
                         prepare_display, require, steady, wait_for)
import run_proof  # noqa: E402
from run_vm import copy  # noqa: E402

# Scud's own files in the home, and the one directory that it has to make for them. Everything else has to be as before.
STATE = f"{HOME}/.local/state"
RECORDS = (f"{HOME}/.local/share/scud", f"{STATE}/scud")
# Where the icon of an entry goes. Its file goes with the entry, and the directories stay.
ICONS = f"{HOME}/.local/share/icons"
OPENER = "/usr/local/bin/scud-lab-open"


def processes(text):
    """Parent and command line of each process, from `ps -o pid=,ppid=,args=`."""
    rows = (line.split(None, 2) for line in text.splitlines())
    return {row[0]: (row[1], row[2] if len(row) == 3 else "") for row in rows}


def chain(running, window_pid, export_id, root, executable):
    """What the owner of a window started for this export: Scud, then Podman with the number of the job.

    Empty as long as any part is missing. The same number is in the environment of the program itself.
    """
    below = {window_pid}
    while more := {pid for pid, (parent, _) in running.items() if parent in below} - below:
        below |= more
    found = started(running, below, export_id, root, executable)
    return {"terminal": running[window_pid][1], **found} if found else {}


def started(running, candidates, export_id, root, executable):
    """The one of these processes that is Scud with this export, and Podman below it."""
    for pid in candidates:
        command = running.get(pid, ("", ""))[1]
        if command.split()[1:3] != ["launch", export_id]:
            continue
        for parent, client in running.values():
            words = client.split()
            job = re.search(r" --env=SCUD_JOB=(\w+) ", client)
            if parent == pid and job and words[1:2] == ["exec"] and words[-2:] == [root, executable]:
                return {"scud": command, "podman": client, "job": job[1]}
    return {}


def program_of(machine, job):
    """The processes that carry the number of a job. Podman's client does not: it only passes it on."""
    found = machine.operator(f"sudo grep -lzx 'SCUD_JOB={job}' /proc/[0-9]*/environ 2>/dev/null || true")
    return re.findall(r"/proc/(\d+)/environ", found)


def running(machine):
    return processes(machine.operator("ps -ewwo pid=,ppid=,args="))


def number_inside(machine, pid):
    """The number that a process has in its container, where a program takes it from for its window."""
    text = machine.operator(f"sed -n 's/^NSpid://p' /proc/{int(pid)}/status 2>/dev/null || true")
    return text.split()[-1] if text.split() else None


def open_entry(machine, export_id, root, application, seconds):
    """Press the key of the session and wait for the program. Returns everything that the check needs."""
    before = machine.windows()
    seen = {"started": machine.operator("date +%s").strip(), "chain": {}, "program": None, "execution": None,
            "passing": {}}
    machine.press("alt", "f2")
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline and seen["program"] is None:
        time.sleep(1)
        now = running(machine)
        for one, window in machine.windows().items():
            seen["passing"] |= {} if one in before else {one: window["class"]}
            if application["windowClass"] == "XTerm":
                seen["chain"] = chain(now, window["pid"], export_id, root, application["executable"]) or seen["chain"]
        if application["windowClass"] != "XTerm":
            # The window belongs to the program itself, so the export is found by its process.
            seen["chain"] = started(now, now, export_id, root, application["executable"]) or seen["chain"]
        programs = program_of(machine, seen["chain"]["job"]) if seen["chain"] else []
        if len(programs) == 1 and machine.process_facts(programs[0]).get("executable") == application["executable"]:
            [seen["program"]] = programs
            now = running(machine)
            monitor = now.get(now.get(seen["program"], ("", ""))[0], ("", ""))[1]
            execution = re.search(r"conmon .* -u ([0-9a-f]{64}) ", monitor)
            seen["execution"] = execution and execution[1]
    # A program that runs may still be about to open its window.
    wait_for(lambda: machine.windows().keys() - before.keys(), 30 if seen["program"] else 0)
    after = machine.windows()
    seen["windows"] = {one: after[one] for one in after.keys() - before.keys()}
    return seen


def launch_problems(seen, process, container, application, release, changed):
    """The rules of the graphical run for a window, with the process that the export started in the place of the
    window's owner, which is the terminal of the host."""
    problems = graphics.window_problems(seen["windows"], process, container, application, release, changed)
    if not seen["chain"]:
        problems.append("the window did not start this export")
    if seen["program"] is None:
        problems.append("no process of the program belongs to this export")
    return problems


def observe(machine, host, export, pins, record):
    """Open, look, close. Then the same entry with nothing behind it."""
    application, root = pins["application"], host.roots["work"]
    # The program is black, as the desktop is by itself. The whole window has to differ on the screen.
    machine.in_session("xsetroot -solid gray50")
    owner = host.inside("work", f"dpkg-query -S {application['executable']}")
    release = host.lab.environment("work")["generations"][-1]["release"]
    empty = steady(machine)
    require([] if not machine.windows() else ["there is one"], "the session has no window before the entry is opened")
    seen = open_entry(machine, export["id"], root, application, 90)
    window = next(iter(seen["windows"].values()), {})
    shown = steady(machine)
    changed = graphics.changed_pixels(empty, shown, window.get("area") or (0, 0, 0, 0))
    [container] = json.loads(machine.user(f"podman inspect {root}"))
    guest = {"mountNamespace": machine.process_facts(container["State"]["Pid"] or 0).get("mountNamespace"), "owner": owner}
    process = machine.process_facts(seen["program"] or 0)
    terminal = machine.process_facts(window.get("pid") or 0)
    picture = graphics.png(shown)
    record |= seen | {"process": process, "terminal": terminal, "container": guest | {"id": container["Id"], "name": root},
                      "changedPixels": changed,
                      "screen": {"size": shown[:2], "pngSha256": hashlib.sha256(picture).hexdigest()}}
    print(json.dumps(record, indent=2))
    print("::group::The screen with the window, as base64 of a PNG\n" + base64.b64encode(picture).decode() + "\n::endgroup::")
    problems = launch_problems(seen, process, guest, application, release, changed)
    require(problems, "one new window shows the program, which this export started in Scud's root")
    require([] if terminal["executable"] == "/usr/bin/xterm" and terminal["mountNamespace"] != guest["mountNamespace"]
            else [json.dumps(terminal)], "the window itself belongs to the terminal of the host")

    # Its own key ends the program, so the keyboard of the session reaches it.
    machine.press("ctrl", "q")
    wait_for(lambda: not machine.windows(), 30)
    wait_for(lambda: not machine.process_facts(seen["program"]), 30)
    closed = steady(machine)
    # Podman's client and its cleanup can both record the end of one command. They have to agree.
    codes = sorted(set(exit_codes(machine, container["Id"], seen["started"], {seen["execution"]})))
    left = graphics.changed_pixels(empty, closed, (0, 0, 0, 0))["outside"]
    record["close"] = {"exitCodes": codes, "pixelsLeft": left}
    require(graphics.close_problems(machine.windows(), bool(machine.process_facts(seen["program"])), codes, left),
            "the program ended with 0 on its own key, and the screen is as before")
    states = [one["state"] for one in host.lab.scud("list")["payload"]["observed"]]
    require([] if states == ["stopped"] else [str(states)], "Scud stopped the root again")

    # The boundary: the entry can still be found and opened, and there is nothing behind it.
    program = application["executable"]
    host.inside("work", f"mv {program} {program}.away")
    nothing = open_entry(machine, export["id"], root, application, 30)
    entry = [path for path in machine.launchers() if path == export["files"][0]["path"]]
    refused = launch_problems(nothing, {}, guest, application, release, {"inside": 0})
    [now] = host.exports(export["name"])
    record["withoutProgram"] = {"entry": entry, "refused": refused, "state": now["state"], "reason": now["reason"],
                                "passing": nothing["passing"]}
    print(json.dumps(record["withoutProgram"], indent=2))
    host.inside("work", f"mv {program}.away {program}")
    require([] if entry and refused and steady(machine) == empty else ["it was accepted"],
            "an entry that is there and opens nothing is no pass")
    require([] if now["state"] == "disabled" else [now["state"]], "the key did reach Scud, which found no program")


def sockets(host):
    """What the root has at the place where programs look for a display."""
    return host.inside("work", "ls -A /tmp/.X11-unix 2>/dev/null || true").split()


def observe_window(machine, host, export, application, bind, record):
    """The same for a program that opens its own window. It gets the display of the session, and nobody else does."""
    root = host.roots["work"]
    owner = host.inside("work", f"dpkg-query -S {application['executable']}")
    release = host.lab.environment("work")["generations"][-1]["release"]
    empty = steady(machine)
    require([] if not machine.windows() else ["there is one"], "the session has no window before the entry is opened")
    seen = open_entry(machine, export["id"], root, application, 90)
    window = next(iter(seen["windows"].values()), {})
    shown = steady(machine)
    changed = graphics.changed_pixels(empty, shown, window.get("area") or (0, 0, 0, 0))
    [container] = json.loads(machine.user(f"podman inspect {root}"))
    guest = {"mountNamespace": machine.process_facts(container["State"]["Pid"] or 0).get("mountNamespace"), "owner": owner}
    process = machine.process_facts(seen["program"] or 0)
    inside = number_inside(machine, seen["program"] or 0)
    environ = machine.operator(f"sudo cat /proc/{int(seen['program'] or 0)}/environ 2>/dev/null | tr '\\0' '\\n' || true")
    display = [line for line in environ.splitlines() if line.startswith(("DISPLAY=", "XAUTHORITY=", "WAYLAND_DISPLAY="))]
    listening = machine.user(f"podman exec {root} find /tmp/.X11-unix -mindepth 1 -printf '%p %m %y\\n' || true").splitlines()
    picture = graphics.png(shown)
    record |= seen | {"process": process, "numberInside": inside, "variables": display, "sockets": listening,
                      "mounts": container["Mounts"], "changedPixels": changed,
                      "container": guest | {"id": container["Id"], "name": root},
                      "screen": {"size": shown[:2], "pngSha256": hashlib.sha256(picture).hexdigest()}}
    print(json.dumps(record, indent=2))
    print("::group::The screen with the window, as base64 of a PNG\n" + base64.b64encode(picture).decode() + "\n::endgroup::")
    problems = launch_problems(seen, process, guest, application, release, changed)
    require(problems, "one new window shows the program, which this export started in Scud's root")
    require([] if inside and window["pid"] == inside else [f"{window['pid']} is not {inside}"],
            "the window says that it is this process")
    own = machine.session["display"]
    number = display[0].removeprefix("DISPLAY=:").split(".")[0] if len(display) == 1 else ""
    require([] if number and display[0] != f"DISPLAY={own}" and listening == [f"/tmp/.X11-unix/X{number} 600 s"]
            else [str(display), str(listening)], "it has one socket of Scud, and neither the session's nor its permission")
    require([] if [mount["Destination"] for mount in container["Mounts"]] == ["/home"] else [str(container["Mounts"])],
            "nothing of the session is mounted in the root")

    machine.press("alt", "f4")
    wait_for(lambda: not machine.windows(), 30)
    wait_for(lambda: not machine.process_facts(seen["program"]), 30)
    closed = steady(machine)
    codes = sorted(set(exit_codes(machine, container["Id"], seen["started"], {seen["execution"]})))
    left = graphics.changed_pixels(empty, closed, (0, 0, 0, 0))["outside"]
    record["close"] = {"exitCodes": codes, "pixelsLeft": left, "socketsLeft": sockets(host)}
    require(graphics.close_problems(machine.windows(), bool(machine.process_facts(seen["program"])), codes, left),
            "the program ended with 0 when its window was closed, and the screen is as before")
    require(record["close"]["socketsLeft"], "nothing in the root leads to the display any more")

    # The boundary: whoever opens the entry has no permission for the display.
    bind(export["files"][0]["path"], "export XAUTHORITY=/nowhere\n")
    refused = open_entry(machine, export["id"], root, application, 20)
    ended = machine.user(f"podman events --stream=false --since {refused['started']} --filter container={container['Id']} "
                         "--filter event=exec_died --format json")
    codes = sorted({json.loads(line).get("ContainerExitCode") for line in ended.splitlines()})
    record["withoutPermission"] = {"windows": refused["windows"], "exitCodes": codes}
    print(json.dumps(record["withoutPermission"]))
    # Scud's own questions end with 0. So the program was started, and gave up by itself.
    require([] if any(codes) else [str(codes)], "without the user's permission for the display the program ends with a failure")
    require([] if not refused["windows"] and steady(machine) == empty else [str(refused["windows"])],
            "and no window opens")


def exported_entry(machine, pins, prepared, reboot):
    record, application = {}, pins["application"]
    native = machine.inventory()
    require(evidence.inventory_delta(prepared["inventory"], native), "the restored host has the prepared inventory")
    display_session(machine, record)
    before, launchers = machine.resources(), machine.launchers()
    require([] if PRESERVED_ENTRY in launchers else ["it is missing"], "the account has an entry of its own")

    machines = {"now": machine}

    def run(user):
        return lambda script: machines["now"].ssh(user, "bash -lc " + shlex.quote(script), check=False)

    lab = Lab(run("scudlab"), run("laboperator"))
    host = Host(lab, True, names=("work",))
    host.change(f"install {application['package']} --env work")
    windowed = pins["window"]
    host.change(f"install {windowed['package']} --env work")
    installed, installed_launchers = machine.resources(), machine.launchers()
    require(graphics.launcher_problems(launchers, installed_launchers, set()), "without an export there is no new entry")
    result, export = host.export(f"{application['package']} --desktop --env work")
    if result["status"] != "success":
        raise Stop(f"the export failed: {json.dumps(result)}")
    entry = export["files"][0]["path"]
    text = machine.user(f"cat {entry}")
    print(text)
    require([] if machine.launchers().keys() - launchers.keys() == {entry} and f" launch {export['id']} -- " in text
            and "\nTerminal=true\n" in text else ["it is another one"], "the one new entry starts this export")

    def bind(path, variables=""):
        """The key does what a menu does, and names no program."""
        opener = base64.b64encode(f"#!/bin/sh\n{variables}exec gio launch {path}\n".encode()).decode()
        machine.operator(f"echo {opener} | base64 -d | sudo install -m 755 /dev/stdin {OPENER}")

    bind(entry)
    record |= {"export": export, "entry": text, "packages": [
        one for one in host.scud("list --env work")["payload"]["packages"] if one["name"] == application["package"]]}
    observe(machine, host, export, pins, record)

    refused, _ = host.export(f"{windowed['package']} --desktop --env work")
    require([] if refused["codes"] == ["desktop-entry-unsupported"] else [json.dumps(refused)],
            "a program with a window needs the display, which nobody gave it")
    result, second = host.export(f"{windowed['package']} --desktop --share display --env work")
    require([] if result["status"] == "success" and result["codes"] == ["display-shared"] else [json.dumps(result)],
            "with the display it has an entry, and the answer says what that means")
    second_entry = second["files"][0]["path"]
    text = machine.user(f"cat {second_entry}")
    print(text)
    require([] if "\nTerminal=false\n" in text else ["it has a terminal"], "the entry opens no terminal")
    bind(second_entry)
    record["window"] = {"export": second, "entry": text}
    observe_window(machine, host, second, windowed, bind, record["window"])

    for one in (export, second):
        retired = host.scud(f"unexport {one['name']}")
        require([] if retired["status"] == "success" and retired["payload"]["change"]["keptFiles"] == []
                else [json.dumps(retired)], "`scud unexport` kept no file")
    machine = machines["now"] = reboot()
    machine.wait_for_session()
    require(graphics.launcher_problems(installed_launchers, machine.launchers(), {entry, second_entry}),
            "in a fresh session the launchers are the ones from before the export")
    after = machine.resources()
    require(machine.user(f"find {ICONS} ! -type d").split(), "the icon of the entry is gone")
    records = {STATE} | {name for name in after.keys() | installed.keys()
                         if f"{name}/".startswith(tuple(f"{directory}/" for directory in (*RECORDS, ICONS)))}
    review = evidence.cleanup_review(installed, after, records)
    print("Changed since before the export:", json.dumps(review, indent=2))
    require(review["unownedChanges"], "every other file of the account is too, except Scud's own records and empty directories for icons")

    # The environment, and its home, which Scud keeps on purpose.
    clean(lab)
    images = {name for name in machine.resources().keys() - before.keys() if name.startswith("image:")}
    machine.user(f"rm -r {' '.join(RECORDS)} {ICONS} && rmdir {STATE} && podman rmi {' '.join(name.removeprefix('image:') for name in images)}")
    final = evidence.cleanup_review(before, machine.resources(), records | images)
    print("After the environment, its image and Scud's records went:", json.dumps(final))
    require([] if final["verdict"] == "complete" else [json.dumps(final)], "the account is as before the first command")
    require(evidence.inventory_delta(native, machine.inventory()), "the host's packages are unchanged")
    return record | {"cleanup": final, "nativeInventorySha256": evidence.sha256(native)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--host-image", type=Path, required=True)
    parser.add_argument("--scud", type=Path, required=True)
    args = parser.parse_args()
    work, vendor = args.work_dir.resolve(), args.host_image.resolve()
    target = json.loads((run_proof.HERE / "target.json").read_text())
    pins = json.loads((HERE / "session.json").read_text())
    display = json.loads((HERE.parent / "display/display.json").read_text())
    display |= {"packages": display["packages"] + pins["packages"], "application": pins["application"]}
    machines = []
    try:
        require([] if run_proof.file_sha256(vendor) == target["host"]["imageSha256"] else ["digest mismatch"], "the host image")
        vendor.chmod(0o444)
        prepared = prepare_display(work, display, run_proof.prepare_reset(work, target, vendor))
        require(prepared["basePackagesChanged"], "the session only added packages")
        require([] if prepared["inventorySha256"] == pins["preparedInventorySha256"]
                else [f"measured {prepared['inventorySha256']}"], "the inventory of the host is the pinned one")
        overlay = work / "export.qcow2"
        new_overlay(overlay, work / "display-reset.qcow2")

        def boot():
            if machines:
                machines.pop().shut_down()
            machines.append(Machine(work, overlay, display["session"]))
            return machines[-1]

        machine = boot()
        (work / "scud").write_bytes(args.scud.read_bytes())
        copy(work, [work / "scud"])
        print(machine.operator("sudo install -m 755 /tmp/scud /usr/local/bin/scud && rm /tmp/scud && scud --version"))
        record = exported_entry(machine, pins, prepared, boot)
        machines.pop().shut_down()
        run = {"revision": os.environ.get("REVISION"), "scudSha256": run_proof.file_sha256(args.scud),
               "hostImageSha256": target["host"]["imageSha256"], "tools": prepared["tools"],
               "preparedInventorySha256": prepared["inventorySha256"], "finishedAt": run_proof.now()}
        print("Run record:", json.dumps({"run": run, "observations": record}, indent=2), sep="\n")
        print("\nFinished. This is a test of Scud's export. The graphical M0 proof: Not run.")
    except (Failed, Stop) as reason:
        print(f"STOP {reason}\nObservations after this point: Not run.", file=sys.stderr)
        return 1
    finally:
        for machine in machines:
            machine.kill()
    return 0


if __name__ == "__main__":
    sys.exit(main())
