"""Why does the digest of DNF's configuration differ sometimes?"""
import difflib
import json
import subprocess

from distributions import FEDORA, Guest
from fedora import UNWRAP, WRAPPER, checks, identity, interface, replacement
from lifecycle import Lab

DUMP = "dnf5 --dump-main-config; echo; echo == $?; dnf5 '--dump-repo-config=*'; echo == $?"


def shell(script):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True)


work = Guest(Lab(shell, shell), FEDORA)
work.scud("sources refresh")
wrong = 0
interface(work)
for turn in range(14):
    checks(work)
    first = work.inside(DUMP + "; true")
    plan = work.scud("install jq --dry-run")["payload"]["plan"]
    work.inside(WRAPPER.format(case='*" replay "*) echo Complete!; exit 0 ;;'))
    claimed = work.scud(f"install jq --plan {plan['id']}")
    odd = "receipt" not in claimed["payload"]
    print("turn", turn, claimed["codes"], flush=True)
    if odd:
        wrong += 1
        print(json.dumps([plan["inputs"]["authority"], claimed["payload"]["plan"]["inputs"]["authority"]], indent=1))
        for _ in range(2):
            text = work.inside(DUMP + "; true")
            print("dump:", text == first)
            print("\n".join(difflib.unified_diff(first.splitlines(), text.splitlines(), lineterm="", n=0))[:3000])
        print(work.inside("rpm -q dnf5 rpm; ls -la /usr/bin/dnf5* /usr/share/pki/rpm-gpg | head -60; date"))
    work.inside(UNWRAP)
    work.scud_reconcile()
print("wrong:", wrong)
