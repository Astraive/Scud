"""Decisions the M0 lab run rests on. Pure functions over captured text; no host access."""

import hashlib
import re

DIGEST = re.compile(r"[0-9a-f]{64}")
PINNED_IMAGE = re.compile(r"[a-z0-9.-]+/[a-z0-9./_-]+@sha256:[0-9a-f]{64}")
TEST_HOME = "/home/scudlab"
APPROVED_REF = "refs/heads/main"
# What rootless Distrobox itself shares. `/` holds other homes, which only file permissions keep closed.
DISTROBOX_PATHS = {
    "/", "/dev", "/dev/null", "/dev/shm", "/etc/hostname", "/etc/hosts", "/etc/resolv.conf", "/run/user/1100",
    "/sys", "/tmp", "/usr/bin/distrobox-export", "/usr/bin/distrobox-host-exec", "/usr/bin/distrobox-init",
}
IDENTITY = ("runId", "targetId", "harnessRevision", "resetSha256", "overlayId")


def sha256(text):
    return hashlib.sha256(text.encode()).hexdigest()


def target_problems(target):
    """A mutable tag, or any input without a digest, blocks both experiments."""
    host, guest = target["host"], target["guest"]
    problems = []
    if not DIGEST.fullmatch(host.get("imageSha256", "")):
        problems.append("the host image has no SHA-256")
    if not DIGEST.fullmatch(host.get("preparedInventorySha256", "")):
        problems.append("the prepared host inventory has no SHA-256")
    if not PINNED_IMAGE.fullmatch(guest.get("image", "")):
        problems.append("the guest image is not pinned by digest")
    return problems


def approval_fields(comment):
    return dict(re.findall(r"^(Target ID|Scope|Baseline owner): *(.*?)[ \r]*$", comment["body"], re.M))


def approval_problems(comment, issue_url, target_id, ref):
    """Check a GitHub issue comment as the approval of exactly this target, for a run on main.

    It shows which member's account posted the text, not that a person wrote it.
    """
    problems = []
    fields = approval_fields(comment)
    if comment["issue_url"] != issue_url:
        problems.append("the comment is not on the target-selection issue")
    if comment["author_association"] not in ("OWNER", "MEMBER"):
        problems.append("the author does not own or belong to the organization")
    if comment.get("performed_via_github_app"):
        problems.append("an app posted the comment, not the person")
    # Others with write access can edit a comment, and it keeps its author.
    if not comment.get("created_at") or comment.get("updated_at") != comment["created_at"]:
        problems.append("the comment was edited, or its times are missing")
    if ref != APPROVED_REF:
        problems.append("an approved run must start from main")
    if fields.get("Target ID") != target_id:
        problems.append("the comment does not name this target ID")
    if fields.get("Scope") != "CLI run only":
        problems.append("the comment does not authorize the CLI run")
    if not re.fullmatch(r"@[A-Za-z0-9](-?[A-Za-z0-9])*", fields.get("Baseline owner", "")):
        problems.append("the comment names no baseline owner by @login")
    return problems


def allocation_problems(allocation, actual_mounts=()):
    """Refuse any path beyond Distrobox's own and the synthetic home, and a session the run kind does not need.

    Paths are compared as declared. The contents of a home are never opened.
    """
    problems = []
    if allocation["testHome"] != TEST_HOME:
        problems.append("the test home is not the synthetic home")
    for path in allocation["sharedPaths"]:
        if path != TEST_HOME and path not in DISTROBOX_PATHS:
            problems.append(f"neither the synthetic home nor one of Distrobox's paths: {path}")
    if (allocation["kind"] == "gui") != bool(allocation["displaySession"]):
        problems.append("only the graphical run may request a display session, and it must name one")
    problems += [
        f"undeclared shared path: {path}"
        for path in sorted(set(actual_mounts) - set(allocation["sharedPaths"]))
    ]
    return problems


def native_inventory(pacman_info):
    """Turn `LC_ALL=C pacman -Qi` into sorted name, architecture, version and reason rows."""
    rows = []
    for record in pacman_info.strip().split("\n\n"):
        field = dict(re.findall(r"^(\S[^:]*?) *: (.*)$", record, re.M))
        reason = {
            "Explicitly installed": "explicit",
            "Installed as a dependency for another package": "dependency",
        }[field["Install Reason"]]
        rows.append(f"{field['Name']} {field['Architecture']} {field['Version']} {reason}")
    return "\n".join(sorted(rows)) + "\n"


def inventory_delta(before, after):
    """Name every package whose row differs. Row order never matters."""
    def rows(text):
        parsed = {}
        for line in text.splitlines():
            name, architecture, rest = line.split(" ", 2)
            # A guest can hold one package for several architectures.
            if parsed.setdefault((name, architecture), rest) != rest:
                raise ValueError(f"two different rows for {name} {architecture}")
        if not parsed:
            raise ValueError("empty inventory")
        return parsed

    old, new = rows(before), rows(after)
    return [
        f"{key[0]} ({key[1]}): {old.get(key, 'absent')} -> {new.get(key, 'absent')}"
        for key in sorted(old.keys() | new.keys())
        if old.get(key) != new.get(key)
    ]


def guest_install_problems(native_before, native_after, guest_before, guest_after, planned):
    """Attribute an install to the guest only if no native row changed at all."""
    problems = [
        f"native inventory changed, attribution stopped: {change}"
        for change in inventory_delta(native_before, native_after)
    ]
    added = set()
    for change in inventory_delta(guest_before, guest_after):
        if ": absent -> " in change:
            added.add(change.split(" ", 1)[0])
        else:
            problems.append(f"unplanned guest change: {change}")
    if "jq" not in added or added != set(planned):
        problems.append(f"the guest gained {sorted(added)}, not the planned {sorted(planned)}")
    return problems


def provider(command):
    """Name what supplies a resolved command: a native package, one guest, or neither."""
    if command["nativeOwner"]:
        return "native:" + command["nativeOwner"]
    if command["wrapperFor"]:
        return "guest:" + command["wrapperFor"]
    return "unidentified"


def launch_problems(alias, native, container, guest_release):
    """Correct output is not enough: the provider and the root it read decide."""
    problems = []
    if provider(alias) != f"guest:{container}":
        problems.append(f"the qualified alias resolves to {provider(alias)}")
    if alias["rootSeen"] != f"ubuntu {guest_release}":
        problems.append(f"the qualified alias ran in root: {alias['rootSeen']}")
    if provider(native) != "native:jq" or native["rootSeen"].split()[0] != "arch":
        problems.append(f"the native control resolves to {provider(native)}")
    if alias["value"] != "expected" or native["value"] != "expected":
        problems.append("a command returned the wrong field value")
    return problems


def cleanup_review(before, after, owned):
    """Sort what differs from the baseline. Never decides to delete anything unowned.

    `before` and `after` map a path or resource name to its content identity.
    """
    changed = {name for name in before.keys() | after.keys() if before.get(name) != after.get(name)}
    remaining = sorted(changed & set(owned))
    unowned = sorted(changed - set(owned))
    verdict = "review" if unowned else "incomplete" if remaining else "complete"
    return {"verdict": verdict, "ownedRemaining": remaining, "unownedChanges": unowned}


def discharge_problems(run, teardown):
    """A teardown receipt settles only the run whose whole identity it carries."""
    problems = [
        f"{key} differs or is missing"
        for key in IDENTITY
        if not run.get(key) or run.get(key) != teardown.get(key)
    ]
    if teardown.get("verdict") != "complete":
        problems.append("the teardown did not complete")
    return problems
