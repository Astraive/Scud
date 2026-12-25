"""Asks for one plan many times and says what differs."""
import json
import subprocess
import sys
import time

sys.path.insert(0, "tests/foreign-root")
from distributions import FEDORA, Guest  # noqa: E402
from fedora import identity, replacement  # noqa: E402
from lifecycle import Lab  # noqa: E402

WRAPPER = r"""set -e
mkdir -p /root/dumps; mv /usr/bin/dnf5 /usr/bin/dnf5.real
cat > /usr/bin/dnf5 << 'END'
#!/bin/sh
case "$*" in
    *--dump-*)
        out=$(/usr/bin/dnf5.real "$@"); code=$?
        name=$(printf '%s\n' "$out" | sha256sum | cut -c 1-12)
        test -e "/root/dumps/$name" || { printf '%s\n' "$out" > "/root/dumps/$name"; date >> "/root/dumps/$name"; }
        printf '%s\n' "$out"; exit $code ;;
esac
exec /usr/bin/dnf5.real "$@"
END
chmod +x /usr/bin/dnf5"""


def shell(script):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True)


work = Guest(Lab(shell, shell), FEDORA)
work.scud("sources refresh")
replacement(work)
identity(work)
work.inside(WRAPPER)
key = work.environment["generations"][0]["guest"]["keyrings"][0]["path"]
SWAP = (f"cp --dereference {key} /root/key; cp --remove-destination $(ls /usr/share/pki/rpm-gpg/"
        f"RPM-GPG-KEY-fedora-3[0-9]-primary | tail -1) {key}")
began, turns, bad = time.monotonic(), 0, 0


def quiet(script):
    return shell(f"podman start {work.root} > /dev/null; podman exec {work.root} sh -c '{script}'; "
                 f"podman stop --time 0 {work.root} > /dev/null").stdout


while time.monotonic() - began < 1500:
    turns += 1
    quiet(SWAP)
    plan = work.scud("install jq --dry-run")["payload"]["plan"]
    done = work.scud(f"install jq --plan {plan['id']}")
    quiet(f"cp /root/key {key}")
    if done["codes"] != ["verification-failed"]:
        bad += 1
        print(turns, round(time.monotonic() - began), json.dumps(done["diagnostics"]), done["progress"], flush=True)
        now = (done["payload"] or {}).get("plan")
        for one in (plan, now):
            print(json.dumps({**one, "impact": None} if one else None), flush=True)
print("turns", turns, "bad", bad)
print(quiet("cd /root/dumps; wc -l *; tail -qn 1 *; for one in *; do for two in *; do test $one = $two || diff $one $two; done; done"))
