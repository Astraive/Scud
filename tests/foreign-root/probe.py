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
for turn in range(8):
    for step in (interface, replacement, identity, checks):
        step(work)
    before = work.inside("rpm -qa | sort")
    plan = work.scud("install jq --dry-run")["payload"]["plan"]
    work.inside(WRAPPER.format(case='*" replay "*) echo Complete!; exit 0 ;;'))
    claimed = work.scud(f"install jq --plan {plan['id']}")
    print("turn", turn, claimed["codes"], flush=True)
    if "receipt" not in claimed["payload"]:
        wrong += 1
        third = work.scud("install jq --dry-run")["payload"]["plan"]
        texts = [work.inside(DUMP + "; true") for _ in range(2)]
        work.inside(UNWRAP)
        fourth = work.scud("install jq --dry-run")["payload"]["plan"]
        texts.append(work.inside(DUMP + "; true"))
        for one in (plan, claimed["payload"]["plan"], third, fourth):
            print("authority:", json.dumps(one["inputs"]["authority"]), one["id"])
        for text in texts:
            print("diff:", "\n".join(difflib.unified_diff(texts[0].splitlines(), text.splitlines(), lineterm="", n=0))[:3000])
        print(texts[0][:6000])
        print(work.inside("rpm -q dnf5 rpm; ls -la --time-style=full-iso /usr/bin/dnf5* /etc/dnf /etc/yum.repos.d; date"))
    else:
        work.inside(UNWRAP)
    work.scud_reconcile()
    rebuilt = work.lab.scud("rebuild fedora")
    work.environment = rebuilt["payload"]["environment"]
    # The checks take the keyring and the root from here.
    work.root = work.environment["generations"][-1]["root"]
    work.scud("sources refresh")
print("wrong:", wrong)
