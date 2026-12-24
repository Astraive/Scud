"""Decisions the graphical M0 run rests on. Pure functions over captured text and pictures; no host access.

What both runs need is in tests/proof/evidence.py.
"""

from pathlib import Path
import re
import struct
import sys
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "proof"))
import evidence

SCOPE = "Graphical run only"


def approval_problems(comment, issue_url, display_id, ref):
    """The rules for the CLI run, with this display's ID and a scope of its own.

    An approval of either run is none of the other.
    """
    cli_scope = "the comment does not authorize the CLI run"
    problems = evidence.approval_problems(comment, issue_url, display_id, ref)
    if evidence.approval_fields(comment).get("Scope") == SCOPE and cli_scope in problems:
        problems.remove(cli_scope)
        return problems
    return problems + ["the comment does not authorize the graphical run"]


def session_problems(session, expected):
    """Why a login is not the named interactive display session. `session` has logind's own words for it."""
    wanted = {"Name": expected["account"], "Type": expected["protocol"], "Class": "user", "Seat": expected["seat"],
              "VTNr": expected["terminal"], "Remote": "no", "Active": "yes", "Service": expected["name"]}
    return [f"{key} is {session.get(key) or 'missing'}, not {value}"
            for key, value in wanted.items() if session.get(key) != value]


def windows(client_list, details):
    """The managed windows, from xprop's list and what xprop and xwininfo say about each."""
    found = {}
    for window in re.findall(r"0x[0-9a-f]+", client_list):
        text = details.get(window, "")

        def field(pattern):
            match = re.search(pattern, text, re.M)
            return match[1] if match else None

        numbers = [field(rf"^ *{name}: +(-?\d+)$") for name in
                   ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height")]
        found[window] = {
            "title": field(r'^WM_NAME\(\w+\) = "(.*)"$'), "class": field(r'^WM_CLASS\(\w+\) = "[^"]*", "(.*)"$'),
            "pid": field(r"^_NET_WM_PID\(CARDINAL\) = (\d+)$"), "map": field(r"^ *Map State: (\w+)$"),
            "area": [int(number) for number in numbers] if None not in numbers else None,
        }
    return found


def window_problems(new, process, container, application, guest_release, changed):
    """A launcher that is registered, or a process that runs, is no window.

    `new` are the managed windows that the launch added, `process` is what the host's kernel says about the owner of
    the one window, and `changed` counts the pixels that the machine's screen shows differently inside it and outside.
    """
    if len(new) != 1:
        return [f"{len(new)} new windows, not one"]
    [window] = new.values()
    problems = []
    if window["class"] != application["windowClass"] or window["map"] != "IsViewable":
        problems.append(f"the window is {window['class']} and {window['map']}")
    if process.get("mountNamespace") is None or process["mountNamespace"] != container["mountNamespace"]:
        problems.append("its process does not run in the guest's container")
    if process.get("root") != f"ubuntu {guest_release}":
        problems.append(f"its process has the root {process.get('root')}")
    if process.get("executable") != application["executable"]:
        problems.append(f"its process runs {process.get('executable')}")
    if container["owner"] != f"{application['package']}: {application['executable']}":
        problems.append(f"the guest's package database says {container['owner']}")
    _, _, width, height = window["area"] or (0, 0, 0, 0)
    if width * height == 0 or changed["inside"] * 2 < width * height:
        problems.append(f"the screen shows only {changed['inside']} other pixels where the window is")
    return problems


def close_problems(remaining, is_running, exit_codes, different):
    """A normal end: the window and the process are gone, the program ended with 0 and the screen is as before."""
    problems = []
    if remaining:
        problems.append(f"still open: {sorted(remaining)}")
    if is_running:
        problems.append("the process still runs")
    if exit_codes != [0]:
        problems.append(f"the launch ended with {exit_codes}")
    if different:
        problems.append(f"{different} pixels are not as before the launch")
    return problems


def result(session, problems):
    """`session` are the problems of the display session, `problems` those of the window. A run without the session is
    no failed GUI run, and never a passed one."""
    if session:
        return "Not run"
    return "fail" if problems else "observed"


def guest_install_problems(native_before, native_after, guest_before, guest_after, planned):
    """Attribute an installation to the guest only if no native row changed at all."""
    problems = [f"native inventory changed, attribution stopped: {change}"
                for change in evidence.inventory_delta(native_before, native_after)]
    changes = evidence.inventory_delta(guest_before, guest_after)
    added = {change.split(" ", 1)[0] for change in changes if ": absent -> " in change}
    if len(added) != len(changes) or added != set(planned) or not added:
        problems.append(f"the guest changed {sorted(changes)}, planned were {sorted(planned)}")
    return problems


def picture(ppm):
    """Width, height and the RGB bytes of a binary PPM file, as QEMU writes it."""
    match = re.match(rb"P6\n(\d+) (\d+)\n255\n", ppm)
    width, height = int(match[1]), int(match[2])
    pixels = ppm[match.end():]
    if len(pixels) != width * height * 3:
        raise ValueError("the picture is incomplete")
    return width, height, pixels


def changed_pixels(before, after, area):
    """How many pixels differ inside of an area and outside. `area` is x, y, width and height."""
    if before[:2] != after[:2]:
        raise ValueError("the screens have different sizes")
    width, height, old = before
    new, counts = after[2], {"inside": 0, "outside": 0}
    x, y, across, down = area
    for row in range(height):
        start = row * width * 3
        if old[start:start + width * 3] == new[start:start + width * 3]:
            continue
        for column in range(width):
            at = start + column * 3
            if old[at:at + 3] != new[at:at + 3]:
                is_inside = x <= column < x + across and y <= row < y + down
                counts["inside" if is_inside else "outside"] += 1
    return counts


def png(image):
    width, height, pixels = image
    rows = b"".join(b"\0" + pixels[at:at + width * 3] for at in range(0, len(pixels), width * 3))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


def launcher_problems(before, after, owned):
    """Compare the launchers of two sessions. An entry of this run that is left blocks the sign-off, like any other."""
    review = evidence.cleanup_review(before, after, owned)
    return ([f"a launcher of this run is left: {path}" for path in review["ownedRemaining"]]
            + [f"another launcher changed: {path}" for path in review["unownedChanges"]])
