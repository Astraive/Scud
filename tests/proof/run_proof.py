"""Run the M0 CLI proof in a disposable Arch VM: python3 tests/proof/run_proof.py --work-dir DIR.

Uses existing tools only; no Scud command exists. Without --approval the run is a rehearsal.
Needs QEMU with KVM, cloud-localds, gpg and ssh. Order and stop rules:
docs/project/management/delivery/m0-run-stop-and-evidence.md
"""

import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import time

import evidence

HERE = Path(__file__).resolve().parent
ISSUE = "https://api.github.com/repos/Astraive/Scud/issues/10"
SSH_PORT = 10022
HOME = evidence.TEST_HOME
ALIAS = "ubuntu-jq"
LAUNCHER = f"{HOME}/.local/bin/{ALIAS}"
PRESERVED = f"{HOME}/scud-lab-preserved"
RESIDUAL = f"{HOME}/unrelated-residual"

USER_DATA = """#cloud-config
users:
  - name: laboperator
    sudo: ALL=(ALL) NOPASSWD:ALL
    shell: /bin/bash
    ssh_authorized_keys: [{key}]
  - name: scudlab
    uid: 1100
    shell: /bin/bash
    ssh_authorized_keys: [{key}]
"""

PREPARE_TOOLS = """echo 'Server = {snapshot}/$repo/os/$arch' | sudo tee /etc/pacman.d/mirrorlist
sudo pacman -Syu --noconfirm --needed jq podman distrobox
grep -q '^scudlab:' /etc/subuid && grep -q '^scudlab:' /etc/subgid
"""

# Runs as root inside the guest before Distrobox installs anything there.
GUEST_SOURCES = """rm -f /etc/apt/sources.list /etc/apt/sources.list.d/*
cat > /etc/apt/sources.list.d/scud-lab.sources <<'SOURCES'
Types: deb
URIs: {snapshot}
Suites: noble noble-updates noble-security
Components: main universe restricted multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
SOURCES
# The bare image has no CA certificates. Package trust still comes from the signature above.
echo 'Acquire::https::CaInfo "/run/host/etc/ca-certificates/extracted/tls-ca-bundle.pem";' \\
  > /etc/apt/apt.conf.d/50scud-lab
"""

# What a name resolves to in this shell, who supplies it, and which root the process itself reads.
OBSERVE = """name={name}; fixture={fixture}
path=$(type -P "$name") || {{ echo path=absent; exit 0; }}
real=$(realpath "$path")
echo "path=$path"
echo "realPath=$real"
echo "nativeOwner=$(pacman -Qqo "$real" 2>/dev/null)"
echo "wrapperFor=$(grep -aqs '^# distrobox_binary$' "$real" && sed -n 's/^# name: //p' "$real")"
echo "version=$("$name" --version)"
echo "value=$("$name" -r .lab.value "$fixture")"
echo "rootSeen=$("$name" -rRs '[capture("(^|\\n)ID=(?<v>[^\\n]+)").v, capture("(^|\\n)VERSION_ID=\\"?(?<v>[^\\"\\n]+)").v] | join(" ")' /etc/os-release)"
"""

TEST_USER_FILES = f"""sudo find / /home /tmp /var/tmp -xdev -path {HOME}/.local/share/containers -prune -o \\
  \\( -uid 1100 -o -uid +99999 \\) -printf '%y %p\\n' | sort -u | while read -r type path; do
    case $type in
      f) echo "$path $(sudo sha256sum "$path" | cut -d' ' -f1)";;
      l) echo "$path $(sudo readlink "$path")";;
      *) echo "$path $type";;
    esac
  done
"""


class Stop(Exception):
    """A stop condition. Nothing after it runs, and nothing unowned is removed."""


def require(problems, stage):
    if problems:
        raise Stop(f"{stage}: " + "; ".join(problems))
    print(f"PASS {stage}", flush=True)


def now():
    return datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def file_sha256(path):
    with open(path, "rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


class Machine:
    """One boot of one overlay, reached over SSH like an ordinary login."""

    def __init__(self, work, overlay, accelerator="kvm", processor="host", options=()):
        self.work = work
        self.process = subprocess.Popen([
            "qemu-system-x86_64", "-machine", f"q35,accel={accelerator}", "-cpu", processor, "-smp", "4", "-m", "6G",
            "-drive", f"file={overlay},if=virtio,format=qcow2",
            "-drive", f"file={work}/seed.img,if=virtio,format=raw,readonly=on",
            "-nic", f"user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:{SSH_PORT}-:22",
            "-device", "virtio-rng-pci", "-display", "none", "-serial", f"file:{work}/serial.log", *options,
        ])
        try:
            self.wait_for_boot()
        except BaseException:
            self.kill()
            raise

    def wait_for_boot(self):
        deadline = time.monotonic() + 300
        while self.ssh("laboperator", "true", check=False).returncode:
            if self.process.poll() is not None or time.monotonic() > deadline:
                raise Stop("the virtual machine did not accept a login")
            time.sleep(3)
        # Exit status 2 means that it finished with recoverable warnings.
        self.operator("sudo cloud-init status --wait || [ $? = 2 ]; systemctl is-system-running --wait || true")

    def ssh(self, user, command, check=True):
        result = subprocess.run([
            "ssh", "-n", "-i", self.work / "key", "-p", str(SSH_PORT),
            "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=5", "-o", "BatchMode=yes",
            # One authenticated login per account stays open, so its user services keep running.
            "-o", "ControlMaster=auto", "-o", f"ControlPath={self.work}/ssh-%r", "-o", "ControlPersist=yes",
            f"{user}@127.0.0.1", command,
        ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=1800)
        if check and result.returncode:
            print(result.stdout, result.stderr, sep="\n", file=sys.stderr)
            raise Stop(f"a command failed for {user}: {command.splitlines()[0]}")
        return result

    def operator(self, script):
        return self.ssh("laboperator", "bash -c " + shlex.quote("set -eo pipefail\n" + script)).stdout

    def user(self, script):
        """Run in a fresh interactive login shell of the test account."""
        return self.ssh("scudlab", "bash -lic " + shlex.quote("set -eo pipefail\n" + script)).stdout

    def inventory(self):
        return evidence.native_inventory(self.operator("LC_ALL=C pacman -Qi"))

    def observe(self, name, fixture, path_prefix=""):
        script = OBSERVE.format(name=name, fixture=fixture)
        if path_prefix:
            script = f"PATH={path_prefix}:$PATH\n{script}"
        return dict(line.split("=", 1) for line in self.user(script).splitlines())

    def resources(self):
        """Everything the test account could leave behind, by name and content identity."""
        found = {}
        for line in self.operator(TEST_USER_FILES).splitlines():
            path, identity = line.rsplit(" ", 1)
            found[path] = identity
        for kind, command in (
            ("container", "podman ps --all --quiet --no-trunc"),
            ("image", "podman images --quiet --no-trunc"),
            ("volume", "podman volume ls --quiet"),
        ):
            found.update((f"{kind}:{name}", "present") for name in self.user(command).split())
        for name in ("jq", ALIAS):
            found[f"command:{name}"] = self.user(f"type -a {name} 2>/dev/null || echo absent").strip()
        # Catches a native transaction even if a later one reversed it.
        found["pacman transactions"] = self.operator("sudo sha256sum < /var/log/pacman.log").split()[0]
        return found

    def shut_down(self):
        self.ssh("laboperator", "sudo systemctl poweroff", check=False)
        try:
            self.process.wait(timeout=120)
        finally:
            self.kill()
        for user in ("laboperator", "scudlab"):
            (self.work / f"ssh-{user}").unlink(missing_ok=True)

    def kill(self):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()


def new_overlay(path, backing):
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", backing, path, "20G"], check=True)
    status = path.stat()
    return f"{status.st_dev}:{status.st_ino}"


def prepare_reset(work, target, vendor):
    """Install the tools, record the cutoff and inventory, then seal that disk read-only."""
    print("::group::Prepare the host tools", flush=True)
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "scud-lab", "-f", work / "key"], check=True)
    (work / "user-data").write_text(USER_DATA.format(key=(work / "key.pub").read_text().strip()))
    (work / "meta-data").write_text("instance-id: scud-lab\nlocal-hostname: scud-lab\n")
    subprocess.run(["cloud-localds", work / "seed.img", work / "user-data", work / "meta-data"], check=True)
    reset = work / "reset.qcow2"
    new_overlay(reset, vendor)
    machine = Machine(work, reset)
    try:
        before = machine.inventory()
        print(machine.operator(PREPARE_TOOLS.format(snapshot=target["host"]["packageSnapshot"])))
        # Settle everything the first use of these tools creates, before the baseline.
        machine.user(f"""
            mkdir -p ~/.local/bin ~/.cache/distrobox {PRESERVED}
            echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bash_profile
            echo 'keep this file' > {PRESERVED}/marker
            podman info > /dev/null""")
        inventory = machine.inventory()
        cutoff = now()
        packages = {line.split()[0]: line.split()[2] for line in inventory.splitlines()}
        tools = {name: packages[name] for name in (*target["host"]["tools"], "crun", "jq")}
        tools["kernel"] = machine.operator("uname -r").strip()
        delta = evidence.inventory_delta(before, inventory)
        print(f"{len(before.splitlines())} packages before, {len(inventory.splitlines())} after preparation")
        print("\n".join(delta))
    finally:
        machine.shut_down()
    reset.chmod(0o444)
    print("::endgroup::\n::group::Prepared host inventory\n" + inventory + "::endgroup::", flush=True)
    return {
        "preparationCutoff": cutoff, "tools": tools, "inventory": inventory,
        "inventorySha256": evidence.sha256(inventory), "resetSha256": file_sha256(reset),
        "vendorPackagesChanged": [change for change in delta if ": absent ->" not in change],
    }


def session_facts(machine):
    """Rootless Podman and the session, measured in the test account's normal login."""
    facts = json.loads(machine.user("""jq -n \\
        --arg uidMap "$(podman unshare cat /proc/self/uid_map | tr -s ' \\n' ' ')" \\
        --arg rootless "$(podman info --format '{{.Host.Security.Rootless}}')" \\
        --arg runtime "$(podman info --format '{{.Host.OCIRuntime.Name}} {{.Host.CgroupManager}} {{.Host.CgroupsVersion}} {{.Store.GraphDriverName}}')" \\
        --arg session "$(loginctl show-session "$XDG_SESSION_ID" -p Name -p Type -p Remote -p Class | tr '\\n' ' ')" \\
        --arg display "${DISPLAY:-}${WAYLAND_DISPLAY:-}$(ls -A /tmp/.X11-unix 2>/dev/null)" \\
        --arg sudo "$(sudo -n true 2>/dev/null && echo allowed || echo refused)" \\
        --arg home "$(getent passwd scudlab | cut -d: -f6)" '$ARGS.named'"""))
    problems = []
    if facts["rootless"] != "true":
        problems.append("Podman is not rootless")
    if facts["display"]:
        problems.append("the command-line run can reach a display session")
    if facts["sudo"] != "refused":
        problems.append("the test account can use sudo on the host")
    if facts["home"] != HOME:
        problems.append("the test account has another home")
    require(problems, "a normal login has rootless Podman, no sudo, no display and the synthetic home")
    return facts


def guest_query(machine, container):
    """Release and package records from one shell in one container instance."""
    out = machine.user(f"""podman exec {container} bash -c '. /etc/os-release
        echo "$ID $VERSION_ID"
        dpkg-query -W -f "\\${{Package}} \\${{Architecture}} \\${{Version}} \\${{db:Status-Status}}\\n"'""")
    release, _, packages = out.partition("\n")
    return release, packages


def command_line_proof(machine, target, allocation, run, prepared):
    names = {"container": f"scud-lab-{run['runId']}", "directory": f"{HOME}/scud-lab-{run['runId']}"}
    fixture = f"{names['directory']}/fixture.json"
    record = {}

    # Baseline: after tool preparation and a restored reset, before the first guest operation.
    native_before = machine.inventory()
    require(evidence.inventory_delta(prepared["inventory"], native_before),
            "the restored host has the prepared inventory")
    record["session"] = session_facts(machine)
    before = machine.resources()
    print("Test account files at baseline:", *sorted(name for name in before if name.startswith("/")), sep="\n  ")
    require([] if before[f"command:{ALIAS}"] == "absent" else ["it already resolves"], "the alias is unoccupied")

    machine.user(f"""mkdir {names['directory']} && cd {names['directory']}
        echo '{{"lab": {{"value": "expected"}}}}' > fixture.json
        echo 'remove this file' > disposable-marker
        cat > guest-sources.sh <<'GUEST'\n{GUEST_SOURCES.format(snapshot=target['guest']['packageSnapshot'])}\nGUEST""")
    native_control = machine.observe("jq", fixture)

    print("::group::Create the guest", flush=True)
    image = target["guest"]["image"]
    machine.user(f"for i in 1 2 3; do podman pull --quiet {image} && exit; sleep 20; done; exit 1")
    # By default Distrobox also writes a desktop entry and an icon, which a command-line run must not do.
    machine.user(f"distrobox create --yes --no-entry --name {names['container']} --image {image} "
                 f"--pre-init-hooks 'sh {names['directory']}/guest-sources.sh'")
    print(machine.user(f"distrobox enter --no-tty {names['container']} -- true 2>&1 | tail -n 40"))
    inspected = json.loads(machine.user(f"podman inspect {names['container']}"))[0]
    container_id = inspected["Id"]
    print("::endgroup::")
    mounts = [mount["Source"] for mount in inspected["Mounts"] if mount["Type"] == "bind"]
    require(evidence.allocation_problems(allocation, mounts), "the guest shares only the declared host paths")
    volumes = [f"volume:{mount['Name']}" for mount in inspected["Mounts"] if mount["Type"] == "volume"]
    release, guest_before = guest_query(machine, container_id)
    require([] if release == f"ubuntu {target['guest']['release']}" else [release], "the guest release is the pinned one")

    print("::group::Install jq in the guest", flush=True)
    simulated = machine.user(f"distrobox enter --no-tty {names['container']} -- apt-get --simulate install jq")
    planned = [line.split()[1] for line in simulated.splitlines() if line.startswith("Inst ")]
    installed = machine.user(f"distrobox enter --no-tty {names['container']} -- sudo apt-get install --yes jq")
    print(installed, "::endgroup::", sep="\n", flush=True)
    installed_at = now()

    # Compare every native row now, before anything else and long before cleanup.
    native_after_install = machine.inventory()
    _, guest_after = guest_query(machine, container_id)
    require(evidence.guest_install_problems(native_before, native_after_install, guest_before, guest_after, planned),
            "only the guest gained jq and its planned dependencies")
    owner = machine.user(f"podman exec {container_id} dpkg-query -S /usr/bin/jq").strip()
    require([] if owner == "jq: /usr/bin/jq" else [owner], "the guest package database owns the guest jq")

    # A guest-side link gives the export its own name, so no native name is ever shadowed.
    machine.user(f"distrobox enter --no-tty {names['container']} -- sh -c "
                 f"'sudo ln -s /usr/bin/jq /usr/local/bin/{ALIAS} && "
                 f"distrobox-export --bin /usr/local/bin/{ALIAS} --export-path {HOME}/.local/bin'")
    alias, native = machine.observe(ALIAS, fixture), machine.observe("jq", fixture)
    launch = (names["container"], target["guest"]["release"])
    require(evidence.launch_problems(alias, native, *launch), "both commands work and have different providers")
    require([] if native == native_control else ["it changed"], "the native control resolves as before")

    machine.user(f"mkdir {names['directory']}/decoy && ln -s /usr/bin/jq {names['directory']}/decoy/{ALIAS}")
    decoy = machine.observe(ALIAS, fixture, path_prefix=f"{names['directory']}/decoy")
    refused = evidence.launch_problems(decoy, native, *launch)
    print("Decoy alias:", json.dumps(decoy), "\nRefused because:", refused)
    require([] if decoy["value"] == "expected" and refused else ["it was accepted"],
            "an alias that is native jq is refused although its output is correct")

    # Before cleanup: account for everything that differs, and record what this run owns.
    during = machine.resources()
    owned = {f"container:{container_id}", f"image:sha256:{inspected['Image']}", *volumes, LAUNCHER, f"command:{ALIAS}",
             *(name for name in during if f"{name}/".startswith(names["directory"] + "/"))}
    native_before_cleanup = machine.inventory()
    require(evidence.inventory_delta(native_before, native_before_cleanup), "native inventory before cleanup")
    require(evidence.cleanup_review(before, during, owned)["unownedChanges"], "every change so far belongs to this run")
    launcher_text = machine.user(f"cat {LAUNCHER}")

    # Teardown, by recorded identity only. Stop halfway to see the orphaned launcher.
    machine.user(f"podman rm --force --volumes {container_id}")
    halfway = evidence.cleanup_review(before, machine.resources(), owned)
    print("Guest retired, launcher left:", json.dumps(halfway))
    require([] if halfway["verdict"] == "incomplete" and f"command:{ALIAS}" in halfway["ownedRemaining"]
            else ["it was not reported"], "an orphaned launcher leaves cleanup incomplete")
    require([] if machine.user(f"cat {LAUNCHER}") == launcher_text else ["it changed"], "the launcher is still this run's")
    machine.user(f"rm {LAUNCHER} && rm -r {names['directory']} && podman rmi {inspected['Image']}")

    native_final = machine.inventory()
    final = evidence.cleanup_review(before, machine.resources(), owned)
    torn_down_at = now()
    print("After cleanup:", json.dumps(final))
    require(evidence.inventory_delta(native_before, native_final), "native inventory after cleanup")
    require([] if final["verdict"] == "complete" else [json.dumps(final)], "only this run's resources are gone")
    # The fixture went with the run's directory; a new copy in the pipe would add a resource.
    resolved = machine.user("type -P jq; pacman -Qqo $(type -P jq)").split()
    require([] if resolved == [native_control["path"], "jq"] else resolved, "native jq still resolves as before")

    machine.user(f"echo 'not from this run' > {RESIDUAL}")
    residual = evidence.cleanup_review(before, machine.resources(), owned)
    print("With an unrelated residual file:", json.dumps(residual))
    kept = machine.user(f"cat {RESIDUAL} {PRESERVED}/marker").splitlines()
    require([] if residual["verdict"] == "review" and residual["unownedChanges"] == [RESIDUAL]
            and kept == ["not from this run", "keep this file"] else [json.dumps(residual)],
            "an unowned residual file asks for review and is kept")

    record |= {
        "containerId": container_id, "containerName": names["container"], "imageId": inspected["Image"],
        "guestRelease": release, "guestPackagesBefore": len(guest_before.splitlines()),
        "guestInventorySha256Before": evidence.sha256(guest_before),
        "guestDelta": evidence.inventory_delta(guest_before, guest_after),
        "nativeInventorySha256": {
            "beforeGuest": evidence.sha256(native_before), "afterInstall": evidence.sha256(native_after_install),
            "beforeCleanup": evidence.sha256(native_before_cleanup), "afterCleanup": evidence.sha256(native_final),
        },
        "resolution": {"alias": alias, "native": native, "decoy": decoy},
        "sharedPaths": sorted(set(mounts)), "owned": sorted(owned),
        "installedAt": installed_at,
    }
    teardown = {key: run[key] for key in evidence.IDENTITY} | {"verdict": final["verdict"], "tornDownAt": torn_down_at}
    return record, teardown


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", type=Path, required=True)
    parser.add_argument("--host-image", type=Path, required=True, help="signature-checked host image")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--approval", type=Path, help="issue comment JSON that approves this target")
    args = parser.parse_args()

    target_text = (HERE / "target.json").read_text()
    target, target_id = json.loads(target_text), evidence.sha256(target_text)
    allocation = json.loads((HERE / "allocation-cli.json").read_text())
    print(f"Target ID: {target_id}")
    approval = {"status": "rehearsal", "baselineOwner": None}
    machine = None
    try:
        require(evidence.target_problems(target), "the target pins host and guest by digest")
        require(evidence.allocation_problems(allocation), "the allocation has a synthetic home and no display")
        if args.approval:
            comment = json.loads(args.approval.read_text())
            require(evidence.approval_problems(comment, ISSUE, target_id, os.environ.get("GITHUB_REF")),
                    "an organization member's comment approves this target")
            approval = {
                "status": "approved", "approvedBy": comment["user"]["login"], "approvedAt": comment["created_at"],
                "approval": comment["html_url"], "approvalBodySha256": evidence.sha256(comment["body"]),
                "baselineOwner": evidence.approval_fields(comment)["Baseline owner"],
            }
        vendor = args.host_image.resolve()
        require([] if file_sha256(vendor) == target["host"]["imageSha256"] else ["digest mismatch"], "the host image")
        vendor.chmod(0o444)

        prepared = prepare_reset(args.work_dir, target, vendor)
        wrong_tools = [f"{name} is {prepared['tools'][name]}" for name, version in target["host"]["tools"].items()
                       if prepared["tools"][name] != version]
        require(wrong_tools + prepared["vendorPackagesChanged"], "the prepared host has the pinned tool versions")
        require([] if prepared["inventorySha256"] == target["host"]["preparedInventorySha256"]
                else [f"measured {prepared['inventorySha256']}"], "the prepared inventory is the pinned one")

        overlay = args.work_dir / f"{args.run_id}.qcow2"
        run = {
            "runId": args.run_id, "nickname": "m0-cli", **approval, "targetId": target_id,
            "harnessRevision": os.environ["REVISION"], "resetSha256": prepared["resetSha256"],
            "overlayId": new_overlay(overlay, args.work_dir / "reset.qcow2"), "tools": prepared["tools"],
            "preparationCutoff": prepared["preparationCutoff"],
            "preparedInventorySha256": prepared["inventorySha256"], "startedAt": now(),
        }
        machine = Machine(args.work_dir, overlay)
        record, teardown = command_line_proof(machine, target, allocation, run, prepared)
        machine.shut_down()
        require([] if file_sha256(args.work_dir / "reset.qcow2") == run["resetSha256"]
                and file_sha256(vendor) == target["host"]["imageSha256"] else ["a sealed disk changed"],
                "the reset and vendor disks are unchanged")
        overlay.unlink()
        require(evidence.discharge_problems(run, teardown), "this run's own teardown receipt discharges it")
        print("Run record:", json.dumps({"run": run, "observations": record, "teardown": teardown}, indent=2), sep="\n")
        print(f"\nCLI proof finished. Status: {approval['status']}. The graphical run, the gate and any Scud command: Not run.")
    except Stop as stop:
        print(f"STOP {stop}\nObservations after this point: Not run.", file=sys.stderr)
        serial = args.work_dir / "serial.log"
        if serial.exists():
            print("Serial console:", *serial.read_text(errors="replace").splitlines()[-40:], sep="\n", file=sys.stderr)
        return 1
    finally:
        if machine:
            machine.kill()
    return 0


if __name__ == "__main__":
    sys.exit(main())
