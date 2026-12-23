"""A pinned Arch root: fetched, verified, sealed, and changed only in throw-away copies of it.

It is a directory that programs are chrooted into on another Linux machine. It shares that
machine's kernel and has no init, so it is neither a virtual machine nor a real host.
"""
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

TARGET = Path(__file__).with_name("target.json")
DATED = re.compile(r"https://archive\.archlinux\.org/repos/\d{4}/\d{2}/\d{2}")
DIGEST = re.compile(r"[0-9a-f]{64}")
# Everything of pacman's that a query could touch.
NATIVE = ("var/lib/pacman", "etc/pacman.conf", "etc/pacman.d", "var/cache/pacman", "var/log/pacman.log")
ENTER = """
root=$1; shift
mount --bind "$root" "$root"
mount -t proc proc "$root/proc"
mount --rbind /dev "$root/dev"
mount -t tmpfs tmp "$root/tmp"
# Not chroot: in one, the kernel refuses new user namespaces, which a preview without root needs.
cd "$root"
pivot_root . .
umount -l .
exec /usr/bin/env -i PATH=/usr/bin HOME=/root LC_ALL=C "$@"
"""


class Refused(Exception):
    pass


def check_target(target):
    """A second run has to select the same packages, so everything is dated or has a digest."""
    if not DATED.fullmatch(target.get("packageSnapshot", "")):
        raise Refused("packageSnapshot is not a dated Arch Linux Archive snapshot")
    lists = target.get("packageLists") or {}
    digests = [target.get("bootstrap", {}).get("sha256"), target.get("installedSha256"), *lists.values()]
    if not lists or not all(DIGEST.fullmatch(digest or "") for digest in digests):
        raise Refused("the bootstrap, every package list and the installed packages need a SHA-256")
    return target


def digest(path):
    with open(path, "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def fetch(url, expected, path):
    # --remote-time keeps the date at which the server published a package list, as pacman does.
    subprocess.run(["curl", "-fsSL", "--proto", "=https", "--retry", "5", "--retry-all-errors",
                    "--remote-time", "-o", path, url], check=True)
    if digest(path) != expected:
        raise Refused(f"{url} is not the pinned file")


def enter(root, *command, network=False, **options):
    """Run a command in the root. Without a network, no refresh can succeed."""
    namespaces = ["--mount", "--pid", "--fork", "--kill-child"] + ([] if network else ["--net"])
    options = {"check": True, "text": True, "capture_output": True} | options
    return subprocess.run(["unshare", *namespaces, "bash", "-euc", ENTER, "enter", root, *command], **options)


def installed_digest(root):
    listing = enter(root, "pacman", "-Q").stdout
    return hashlib.sha256(listing.encode()).hexdigest()


def prepare(target, work):
    """Build the root from the pins. pacman never refreshes a list here: the verified ones are put in place."""
    archive = work / "bootstrap.tar.zst"
    fetch(target["bootstrap"]["url"], target["bootstrap"]["sha256"], archive)
    subprocess.run(["tar", "--zstd", "--numeric-owner", "-xpf", archive, "-C", work], check=True)
    archive.unlink()
    root = work / "root.x86_64"
    snapshot = target["packageSnapshot"]
    (root / "etc/pacman.d/mirrorlist").write_text(f"Server = {snapshot}/$repo/os/$arch\n")
    shutil.copyfile("/etc/resolv.conf", root / "etc/resolv.conf")
    sync = root / "var/lib/pacman/sync"
    sync.mkdir(exist_ok=True)
    for name, expected in target["packageLists"].items():
        fetch(f"{snapshot}/{name}/os/x86_64/{name}.db", expected, sync / f"{name}.db")

    def pacman(*arguments):
        enter(root, "pacman", "--noconfirm", *arguments, network=True, capture_output=False)

    enter(root, "pacman-key", "--init")
    enter(root, "pacman-key", "--populate", "archlinux")
    pacman("-S", "--needed", "archlinux-keyring")
    pacman("-Suu")
    pacman("-S", "--needed", *target["packages"])
    enter(root, "sh", "-c", "echo 'de_DE.UTF-8 UTF-8' > /etc/locale.gen && locale-gen")
    version = enter(root, "pacman", "-Q", "pacman").stdout.split()[1]
    if version != target["pacman"]:
        raise Refused(f"the root has pacman {version}, not the pinned {target['pacman']}")
    found = installed_digest(root)
    if found != target["installedSha256"]:
        raise Refused(f"the installed packages have the digest {found}, not the pinned one")
    return root


@contextmanager
def disposable(root, work):
    """A writable copy of the sealed root. Leaving it discards every change."""
    layers = Path(tempfile.mkdtemp(dir=work))
    for name in ("upper", "work", "root"):
        (layers / name).mkdir()
    copy = layers / "root"
    options = f"lowerdir={root},upperdir={layers / 'upper'},workdir={layers / 'work'}"
    subprocess.run(["mount", "-t", "overlay", "overlay", "-o", options, copy], check=True)
    try:
        yield copy
    finally:
        subprocess.run(["umount", copy], check=True)
        shutil.rmtree(layers)


def fingerprint(root):
    """Contents and modification time of every native file and directory."""
    seen = {}
    for name in NATIVE:
        top = root / name
        for path in [top, *top.rglob("*")] if top.exists() else []:
            if path.is_socket():
                continue
            contents = digest(path) if path.is_file() else None
            seen[str(path.relative_to(root))] = (path.stat().st_mtime_ns, contents)
    return seen


WRITE = re.compile(r"\bO_(?:WRONLY|RDWR|CREAT|TRUNC|APPEND)\b")
READ_CALL = re.compile(r"\d+\s+open(?:at2?)?\(")


def writes(trace):
    """The traced calls that write or try to, apart from terminals and null devices."""
    found = []
    for line in trace.splitlines():
        if "(" not in line or READ_CALL.match(line) and not WRITE.search(line):
            continue
        if not re.search(r'"/dev/(?:null|tty)"', line):
            found.append(line)
    return found


def load():
    return check_target(json.loads(TARGET.read_text()))
