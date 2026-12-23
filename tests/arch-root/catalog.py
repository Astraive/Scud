"""Look up packages of Ubuntu and openSUSE with Scud in throw-away copies of the pinned Arch root.

The metadata is the distributions' own, fetched from their servers. Only the keys are checked against pinned
fingerprints here, because Scud leaves that to whoever approves a source.
"""
import gzip
import hashlib
import json
from pathlib import Path
import subprocess
import urllib.request

from arch_root import enter, fingerprint
from lifecycle import Lab, expect, heading

UBUNTU = "http://archive.ubuntu.com/ubuntu"
LEAP = "https://download.opensuse.org/distribution/leap/15.6/repo/oss"
TUMBLEWEED = "https://download.opensuse.org/tumbleweed/repo/oss"
# Ubuntu Archive Automatic Signing Key (2018), and the openSUSE Project Signing Keys.
UBUNTU_KEY = "F6ECB3762474EDA9D21B7022871920D1991BC93C"
OPENSUSE_KEYS = {"AD485664E901B867051AB15F35A2F86E29B700A4", "22C07BA534178CD02EFE22AAB88B2FD43DBDC284"}
TESTER = ("setpriv", "--reuid=tester", "--regid=tester", "--clear-groups", "env", "HOME=/home/tester")
SETTINGS = f"""schema = 1

[[sources]]
id = "ubuntu-24.04"
ecosystem = "apt"
distribution = "ubuntu"
release = "24.04"
suite = "noble"
origin = "Ubuntu"
arch = "amd64"
repositories = ["main", "universe"]
mirrors = ["{UBUNTU}"]
keyring = "/etc/scud/keys/ubuntu.gpg"

[[sources]]
id = "leap-15.6"
ecosystem = "rpm"
distribution = "opensuse-leap"
release = "15.6"
origin = "cpe:/o:opensuse:leap:15.6"
arch = "x86_64"
repositories = ["oss"]
mirrors = ["{LEAP}"]
keyring = "/etc/scud/keys/opensuse.gpg"
"""


def download(address):
    with urllib.request.urlopen(address, timeout=120) as answer:
        return answer.read()


def keyrings(root):
    keys = root / "etc/scud/keys"
    keys.mkdir(parents=True)
    ubuntu = Path("/usr/share/keyrings/ubuntu-archive-keyring.gpg").read_bytes()
    (keys / "ubuntu.gpg").write_bytes(ubuntu)
    # The copy beside the list of Leap 15.6 has expired, and Scud refuses that. This one is kept up to date.
    armored = download(f"{TUMBLEWEED}/repodata/repomd.xml.key")
    print(subprocess.run(["gpg", "--show-keys"], input=armored, capture_output=True, check=True).stdout.decode())
    (keys / "opensuse.gpg").write_bytes(subprocess.run(["gpg", "--dearmor"], input=armored, capture_output=True, check=True).stdout)


def ubuntu_record(repository, name):
    """The record in Ubuntu's own list, found without Scud."""
    path = f"{repository}/binary-amd64/Packages.gz"
    release = download(f"{UBUNTU}/dists/noble/InRelease").decode()
    contents = download(f"{UBUNTU}/dists/noble/{path}")
    expect(hashlib.sha256(contents).hexdigest() in release, f"control: Ubuntu's release file names {path}")
    records = gzip.decompress(contents).decode().split("\n\n")
    return next(record for record in records if record.startswith(f"Package: {name}\n"))


def approve(lab, source, expected, user):
    review = lab.scud("sources", "approve", source, user=user)["payload"]["review"]
    print(json.dumps(review, indent=2))
    expect(expected & set(review["keys"]) and not review["approved"], f"{source}: the review shows the pinned key")
    done = lab.scud("sources", "approve", source, "--policy", review["policyRevision"], user=user)
    expect(done["status"] == "success", f"{source}: exactly that policy is approved")


def foreign(root):
    heading("Catalog: Ubuntu and openSUSE beside the native packages")
    lab = Lab(root)
    enter(root, "useradd", "--create-home", "tester")
    keyrings(root)
    (root / "etc/scud/settings.toml").write_text(SETTINGS)
    native, installed = fingerprint(root), lab.installed()
    text = download(f"{LEAP}/repodata/repomd.xml").decode()
    print(text[:3000])
    import re
    primary = re.search(r'href="(repodata/[^"]*primary.xml[^"]*)"', text)[1]
    data = download(f"{LEAP}/{primary}")
    print(primary, len(data), data[:8])
    refused = lab.scud("sources", "refresh", user=TESTER)
    expect((refused["exit"], refused["code"]) == (4, "source-not-approved"), "before an approval nothing is fetched")
    approve(lab, "ubuntu-24.04", {UBUNTU_KEY}, TESTER)
    approve(lab, "leap-15.6", OPENSUSE_KEYS, TESTER)
    fetched = lab.scud("sources", "refresh", user=TESTER, network=True)
    print(json.dumps(fetched["payload"]["sources"], indent=2))
    expect(fetched["status"] == "success", "an ordinary user fetches both, and pacman is left out")
    records = {source["sourceId"]: source["snapshot"]["records"] for source in fetched["payload"]["sources"]}
    expect(records["ubuntu-24.04"] > 50000 and records["leap-15.6"] > 10000, f"the lists are complete: {records}")

    # From here on there is no network.
    found = lab.scud("search", "jq", user=TESTER)["payload"]["candidates"]
    exact = {c["sourceId"]: (c["ecosystem"], c["repository"], c["versionRaw"], c["arch"], c["cpu"])
             for c in found if c["name"] == "jq"}
    print(json.dumps(exact, indent=2))
    expect(set(exact) == {"arch", "ubuntu-24.04", "leap-15.6"}, "three sources have a jq, and each stays its own")
    record = ubuntu_record("main", "jq")
    detail = lab.scud("info", "ubuntu-24.04:jq", user=TESTER)["payload"]["package"]
    expect(detail["raw"]["text"] == record and f"SHA256: {detail['artifactSha256']}\n" in record
           and f"Version: {detail['versionRaw']}\n" in record, "scud info has Ubuntu's own record, unchanged")
    expect(detail["installed"] == [] and detail["environments"] == [], "the jq of the host is not the one of Ubuntu")
    print(enter(root, *TESTER, "/opt/scud", "info", "leap-15.6:jq").stdout)

    chosen = lab.scud("install", "tree", "--dry-run", user=TESTER)
    routing = {c["sourceId"]: c["decision"] for c in chosen["payload"]["routing"]["considered"]}
    expect(chosen["payload"]["plan"]["target"]["backend"] == "pacman"
           and routing == {"arch": "selected", "ubuntu-24.04": "native-preferred", "leap-15.6": "native-preferred"},
           f"a plain name goes to pacman: {routing}")
    for name in ("ubuntu-24.04:tree", "ubuntu-minimal"):
        pending = lab.scud("install", name, "--dry-run", user=TESTER)
        expect(pending["code"] == "environment-required" and "plan" not in pending["payload"]
               and pending["payload"]["pending"]["missing"][0]["distribution"] == "ubuntu",
               f"{name}: {pending['diagnostics'][0]['message']}")
    print(enter(root, *TESTER, "/opt/scud", "install", "ubuntu-24.04:tree", "--dry-run").stdout)

    preview = lab.scud("sources", "disable", "arch", "--dry-run", user=TESTER)["payload"]["switch"]
    own = enter(root, "pacman", "-Qqn").stdout.split()
    expect([p["name"] for p in preview["dependants"]] == sorted(own) and not preview["applied"],
           f"{len(own)} installed packages came from Arch's repositories, as pacman says too")
    expect((fingerprint(root), lab.installed()) == (native, installed),
           "pacman's lists, packages, configuration, keyring, lock and log are as before")

    heading("Catalog: keys count for one source")
    trusted = enter(root, "pacman-key", "--list-keys", UBUNTU_KEY, check=False)
    expect(trusted.returncode != 0, "pacman did not get Ubuntu's key")
    # A repository that a key of pacman's keyring signed, for a source that has only Ubuntu's keys.
    lab.sh("mkdir -p /srv/own/dists/noble; cd /srv/own/dists/noble; printf 'Origin: Ubuntu\\nSuite: noble\\n' > Release;"
           "GNUPGHOME=/root/gnupg gpg -q --batch --output InRelease --clearsign Release")
    settings = root / "etc/scud/settings.toml"
    settings.write_text(SETTINGS.replace(UBUNTU, "file:///srv/own"))
    result = lab.scud("sources", "refresh", "--source", "ubuntu-24.04", user=TESTER)
    expect((result["exit"], result["code"]) == (5, "source-signature-invalid"),
           f"a key that pacman trusts signs nothing for Ubuntu: {result['diagnostics'][0]['message']}")
    kept = lab.scud("search", "ubuntu-24.04:jq", user=TESTER)
    expect(kept["code"] == "source-metadata-old" and kept["payload"]["total"] > 0, "and the set of before is still there")


STEPS = (foreign,)
