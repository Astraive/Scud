"""Debian, Kali and Fedora: each root keeps to its own packages, and Ubuntu's root and the host do not notice."""
from dataclasses import dataclass
import json
import shlex
import time

from fedora import check_fedora
from lifecycle import Failed, expect, heading
from packages import Packages

LISTS = "/var/lib/apt/lists"
# A file of the user with its owner, its rights and its time.
DATA = "cd {}/kept && stat -c '%u:%g %a %Y %s' note && cat note"


@dataclass(frozen=True)
class Distribution:
    name: str
    release: str
    suites: frozenset
    # Everything that decides where packages come from, and the native inventory.
    sources: str
    inventory: str

    @property
    def create(self):
        return f"create {self.name} --distro {self.name} --release {self.release}"


APT = {"sources": "find -L /etc/apt /usr/share/keyrings -type f -exec sha256sum {} + | LC_ALL=C sort",
       "inventory": "dpkg-query -W -f '${Package} ${Version} ${db:Status-Status}\\n' | LC_ALL=C sort"}
DNF = {"sources": "find /etc/dnf /etc/yum.repos.d /usr/share/dnf5 /usr/share/pki/rpm-gpg -type f -exec sha256sum {} + "
                  "| LC_ALL=C sort",
       "inventory": "rpm -qa | LC_ALL=C sort"}
UBUNTU = Distribution("ubuntu", "24.04", frozenset({"noble", "noble-updates", "noble-backports", "noble-security"}), **APT)
DEBIAN = Distribution("debian", "13", frozenset({"trixie", "trixie-updates", "trixie-security"}), **APT)
KALI = Distribution("kali", "2026.4", frozenset({"kali-last-snapshot"}), **APT)
FEDORA = Distribution("fedora", "45", frozenset({"fedora", "updates", "fedora-cisco-openh264"}), **DNF)


class Guest(Packages):
    def __init__(self, lab, distribution):
        self.lab, self.distribution, self.name = lab, distribution, distribution.name
        created = lab.scud(distribution.create)
        if created["status"] != "success":
            print(json.dumps(created, indent=2))
        expect(created["status"] == "success", f"an environment with {self.name} {distribution.release}")
        self.environment = lab.environment(self.name)
        root = self.environment["generations"][0]
        self.root = root["root"]
        guest = root["guest"]
        print(json.dumps({"image": root["image"], "guest": guest}, indent=2))
        expect((guest["distribution"], guest["release"]) == (self.name, distribution.release),
               "that is what the root says about itself")
        expect({suite for one in guest["repositories"] for suite in one["suites"]} == distribution.suites,
               "with the approved repositories and no other")
        # Another text in each volume, so that a wrong one would be noticed.
        self.inside(f"mkdir /home/kept && printf '%s\\n' 'only in {self.name}' '  $HOME' > /home/kept/note && "
                    "chmod 640 /home/kept/note")
        self.data = self.inside(DATA.format("/home"))
        print("     " + self.data.replace("\n", "\n     "))

    def keeps(self, moment):
        expect(self.inside(DATA.format("/home")) == self.data, f"{moment}, the file in /home of {self.name} is the same")

    def rebuild(self):
        """A new root for the same data."""
        rebuilt = self.lab.scud(f"rebuild {self.name}")
        expect(rebuilt["status"] == "success", f"{self.name} is rebuilt")
        newest = max(rebuilt["payload"]["environment"]["generations"], key=lambda one: one["generation"])
        expect(newest["root"] != self.root, f"in generation {newest['generation']} it has another root")
        self.root = newest["root"]

    def retire(self):
        """Removes the environment and then, as only a person may, its data."""
        [volume] = self.environment["dataVolumes"]
        removed = self.lab.scud(f"remove {self.name} --yes")["payload"]["removed"]
        expect(removed["keptVolumes"] == [volume] and self.root in removed["roots"]
               and [name for name in self.lab.held() if name in (volume, *removed["roots"])] == [volume],
               f"of {self.name} only the volume is left")
        place = self.lab.text(f"podman volume inspect --format '{{{{.Mountpoint}}}}' {volume}")
        kept = self.lab.text("podman unshare sh -c " + shlex.quote(DATA.format(place)))
        expect(kept == self.data, "and the file in it is the same, without any root")
        self.lab.text(f"podman volume rm {volume}")

    def now(self):
        """What a neighbor must not change."""
        text = self.inside(f"{{ {self.distribution.sources}; {self.distribution.inventory}; }} | sha256sum", check=False)
        if len(text.split()[0]) != 64:
            raise Failed(f"no answer from {self.name}")
        return text


def inventories(guests, host):
    return {"host": host(), **{guest.name: guest.now() for guest in guests}}


def refresh(work):
    result = work.scud("sources refresh")
    print(json.dumps(result["payload"], indent=2))
    if result["status"] != "success":
        print(result["codes"], result["progress"])
    indexes = {index["repository"]: index["publishedAt"] for index in result["payload"]["indexes"]}
    expect(result["status"] == "success" and set(indexes) == work.distribution.suites and all(indexes.values()),
           "every approved list is here and says when it was published")


def round_trip(work, neighbors, native):
    """Install, run and remove `jq`. Only this root may change. `native` gives what its own solver selects."""
    heading(f"{work.name}: install, run, remove")
    before = inventories(neighbors, work.lab.host)
    own = work.now()
    packages = work.inside(work.distribution.inventory)
    plan = work.plan("install jq")
    print(json.dumps(plan, indent=2))
    chosen = {(action["name"], action["afterVersionRaw"]) for action in plan["actions"]}
    expect(chosen == native() and len(chosen) > 1, "the plan has what the root's own solver selects")
    expect({action["artifact"]["sourceId"] for action in plan["actions"]} == {work.name}
           and {action["artifact"]["repository"] for action in plan["actions"]} <= work.distribution.suites
           and set(plan["inputs"]["packageLists"]) == work.distribution.suites,
           "every package is from this distribution's own repositories")
    expect(work.now() == own, "a preview installs nothing")
    receipt = work.change("install jq")
    print(json.dumps({"evidence": receipt["evidence"], "completion": receipt["completion"],
                      "outcome": receipt["outcome"]}, indent=2))
    listed = {(name, package["versionRaw"]) for name, package in work.installed().items()}
    expect(chosen <= listed and receipt["outcome"]["state"] == "succeeded", "the native database has every one of them")
    expect(work.lab.text(f"echo '{{\"a\": [1, 2]}}' | scud exec {work.name} -- jq .a[1]") == "2", "the program works")
    expect(before == inventories(neighbors, work.lab.host), "the host and the other roots are what they were")
    work.keeps("after the installation")
    new = sorted(action["name"] for action in plan["actions"] if action["effect"] == "install" and action["name"] != "jq")
    for name in ("jq", *new):
        work.change(f"remove {name}")
    left = work.inside(work.distribution.inventory)
    # A dependency that was there before may have been updated for it.
    changed = tuple(action["name"] for action in plan["actions"] if action["effect"] != "install")

    def others(listing):
        return {line for line in listing.splitlines() if "config-files" not in line and not line.startswith(changed)}

    expect(others(left) == others(packages), "after the removal the native database is the one from before")
    expect(work.lab.user(f"scud exec {work.name} -- jq --version").returncode == 127, "and nothing starts it any more")
    expect(before == inventories(neighbors, work.lab.host), "the host and the other roots are still what they were")
    work.keeps("after the removal")
    return {name: version for name, version in chosen}["jq"]


def apt_solver(work):
    def solve():
        text = work.inside("apt-get -s install jq | sed -n 's/^Inst \\([^ ]*\\) (\\([^ ]*\\) .*/\\1 \\2/p'")
        return {tuple(line.split()) for line in text.splitlines()}
    return solve


def origins(guests):
    heading("The same package name in every distribution")
    found = {}
    for guest in guests:
        package = guest.scud("info jq")["payload"]["package"]
        found[guest.name] = (package["sourceId"], package["repository"], package["versionRaw"])
        print(f"     {guest.name}: {found[guest.name]}")
    expect(all(name == source for name, (source, _, _) in found.items()) and len(set(found.values())) == len(guests),
           "each candidate names its own distribution, repository and version")
    addresses = {guest.name: {one["uri"] for one in guest.environment["generations"][0]["guest"]["repositories"]}
                 for guest in guests}
    expect(sum(map(len, addresses.values())) == len(set().union(*addresses.values())), "no two share an address")


def debian(work):
    heading("debian: a release that is not the one of its suite")
    # Debian signs `trixie-updates` with the same key, and its lists fit to it.
    prefix = f"{LISTS}/deb.debian.org_debian_dists_"
    work.inside(f"""set -e; mkdir /root/lists; cp -a {prefix}trixie_* /root/lists; rm {prefix}trixie_*
        for file in {prefix}trixie-updates_*; do cp -a $file {prefix}trixie_${{file#{prefix}trixie-updates_}}; done""")
    before = work.now()
    expect(work.blocked("install jq") == {"package-lists"} and work.now() == before, "another release offers nothing")
    work.inside(f"rm {prefix}trixie_*; cp -a /root/lists/* {LISTS}/ && rm -r /root/lists")
    expect(not work.plan("install jq")["blockers"], "with its own release again it does")
    source = "/etc/apt/sources.list.d/ubuntu.sources"
    work.inside(f"printf 'Types: deb\\nURIs: http://archive.ubuntu.com/ubuntu/\\nSuites: noble\\nComponents: main\\n"
                f"Signed-By: /usr/share/keyrings/debian-archive-keyring.pgp\\n' > {source}")
    expect(work.blocked("update") == {"unapproved-source"}, "Ubuntu's archive is no source for Debian")
    work.inside(f"rm {source}")


def kali(work):
    heading("kali: a snapshot that is not the approved one")
    [approved] = [one["snapshots"] for one in work.environment["generations"][0]["repositories"]]
    release = f"{LISTS}/http.kali.org_kali_dists_kali-last-snapshot_InRelease"
    # A comment beside the signature is not signed. So this is a valid release with another digest, as the next one will be.
    work.inside(f"cp -a {release} /root/release && sed -i '/^-----BEGIN PGP SIGNATURE/a Comment: another file' {release}")
    before = work.now()
    expect(work.blocked("install jq") == {"package-lists"} and work.now() == before,
           f"only the release {approved['kali-last-snapshot'][:12]} offers anything")
    work.inside(f"cp -a /root/release {release} && rm /root/release")
    expect(not work.plan("install jq")["blockers"], "and it still does")


def has_moved_on(work):
    """The approved snapshot lasts until Kali's next release. After that Scud has to refuse, and only that is tested."""
    result = work.scud("sources refresh")
    if result["status"] == "success":
        return False
    print(result["progress"])
    before = work.now()
    expect("was approved with the one" in result["progress"] and work.blocked("install jq") == {"package-lists"}
           and work.now() == before, "Kali has a new snapshot, and nothing is installed from it")
    print("Not run: everything else about Kali, until the new snapshot is approved")
    return True


def snapshot(work):
    lists = work.plan("install jq")["inputs"]["packageLists"]
    print(f"     {lists}")
    return lists


def others(lab):
    heading("Releases and architectures that nobody approved")
    before = lab.held()
    for name, release in (("debian", "12"), ("debian", "trixie"), ("kali", "kali-rolling"), ("fedora", "44"),
                          ("fedora", "rawhide")):
        refused = lab.scud(f"create other --distro {name} --release {release}")
        expect(refused["codes"] == ["image-not-approved"] and refused["status"] == "unauthorized", f"{name} {release}")
    expect(lab.held() == before, "nothing was created for them")


def host_only(ubuntu, first, fedora):
    heading("Packages that belong to the host")
    for work, name in ((ubuntu, "linux-image-generic"), (first, "linux-image-amd64"), (fedora, "kernel"),
                       (fedora, "microcode_ctl"), (first, "grub-efi-amd64")):
        started = f"podman inspect --format '{{{{.State.StartedAt}}}}' {work.root}"
        before = work.lab.text(started)
        refused = work.scud(f"install {name}")
        expect(refused["codes"] == ["host-only"] and refused["status"] == "rejected" and work.lab.text(started) == before,
               f"{refused['diagnostics'][0]['message']} The root was not even started.")
    # The name says nothing, but it needs a kernel.
    expect("host-only" in ubuntu.blocked("install linux-aws"), "nor as a dependency")
    # Fedora calls the library of this utility as it calls drivers.
    for work, name in ((first, "kmod"), (fedora, "kmod"), (fedora, "kmod-devel")):
        expect(not work.plan(f"install {name}")["blockers"], f"{work.name}: the utility {name} can go on")


def check_distributions(lab):
    started = time.monotonic()
    others(lab)
    ubuntu, first, rolling, fedora = (Guest(lab, one) for one in (UBUNTU, DEBIAN, KALI, FEDORA))
    guests = [ubuntu, first, rolling, fedora]
    heading("The package lists")
    is_over = has_moved_on(rolling)
    current = [guest for guest in guests if guest is not rolling or not is_over]
    for guest in current:
        refresh(guest)
    origins(current)
    host_only(ubuntu, first, fedora)
    round_trip(first, [ubuntu, rolling, fedora], apt_solver(first))
    debian(first)
    if not is_over:
        begun = snapshot(rolling)
        round_trip(rolling, [ubuntu, first, fedora], apt_solver(rolling))
        refresh(rolling)
        expect(snapshot(rolling) == begun, "Kali's snapshot did not change during this run, so its result counts")
        kali(rolling)
    check_fedora(fedora, [ubuntu, first, rolling], round_trip)
    heading("The data in /home after a rebuild and after the environment")
    for guest in guests:
        guest.rebuild()
        guest.keeps("after the rebuild")
        guest.retire()
    expect(lab.held() == [], "no container or volume of Scud is left")
    print(f"{time.monotonic() - started:.0f} seconds")

