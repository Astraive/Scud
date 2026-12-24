"""Why does the digest of DNF's configuration differ sometimes?"""
import difflib
import json
import subprocess

from distributions import FEDORA, Guest
from fedora import UNWRAP, WRAPPER
from lifecycle import Lab

DUMP = "dnf5 --dump-main-config; echo; echo == $?; dnf5 '--dump-repo-config=*'; echo == $?"


def shell(script):
    return subprocess.run(["bash", "-c", script], capture_output=True, text=True)


work = Guest(Lab(shell, shell), FEDORA)
work.scud("sources refresh")
wrong = 0
for turn in range(25):
    first = work.inside(DUMP + "; true")
    plan = work.scud("install jq --dry-run")["payload"]["plan"]
    work.inside(WRAPPER.format(case='*" replay "*) echo Complete!; exit 0 ;;'))
    texts = [work.inside(DUMP + "; true") for _ in range(2)]
    second = work.scud("install jq --dry-run")["payload"]["plan"]
    work.inside(UNWRAP)
    same = plan["inputs"]["authority"] == second["inputs"]["authority"]
    print(turn, same, [text == first for text in texts], flush=True)
    if not same or any(text != first for text in texts):
        wrong += 1
        print(json.dumps([plan["inputs"]["authority"], second["inputs"]["authority"]]))
        for text in texts:
            print("\n".join(difflib.unified_diff(first.splitlines(), text.splitlines(), lineterm="", n=0))[:3000])
print("wrong:", wrong)
