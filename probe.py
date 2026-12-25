"""Asks for one plan many times and says what differs."""
import json
import subprocess
import sys
import time

sys.path.insert(0, "tests/foreign-root")
from distributions import FEDORA, Guest  # noqa: E402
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
work.inside(WRAPPER)
key = work.environment["generations"][0]["guest"]["keyrings"][0]["path"]
began, seen, turns = time.monotonic(), {}, 0
while time.monotonic() - began < 1500:
    if turns % 3 == 0:
        shell(f"podman start {work.root}; podman exec {work.root} sh -c 'cp --dereference {key} /root/key; "
              f"cp --remove-destination /root/key {key}'; podman stop --time 0 {work.root}")
    result = work.scud("install jq --dry-run")
    turns += 1
    plan = (result["payload"] or {}).get("plan")
    if not plan:
        print("no plan", result["codes"], result["progress"], json.dumps(result["diagnostics"]), flush=True)
        continue
    plan["impact"] = None
    seen.setdefault(plan["id"], [plan, []])[1].append((turns, round(time.monotonic() - began)))
print(turns, {id: (len(when), when[:3], when[-2:]) for id, (_, when) in seen.items()})
for plan, _ in seen.values():
    print(json.dumps(plan, indent=1))
print(work.inside("cd /root/dumps; wc -l *; for one in *; do for two in *; do test $one = $two || diff $one $two; done; done", check=False))
