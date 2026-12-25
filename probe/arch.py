import sys, tempfile, json, subprocess, time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tests/arch-root"))
from arch_root import disposable, enter, load, prepare
from lifecycle import Lab, SLOW
from updates import WAITING_HOOK
def show(root, script, **o):
    d = enter(root, "sh", "-c", script, check=False, **o); print(f"$ {script}\n{d.stdout}{d.stderr}[exit {d.returncode}]\n", flush=True); return d
with tempfile.TemporaryDirectory() as w:
    w = Path(w); root = prepare(load(), w)
    show(root, "python3 --version; which curl ip mkfs.ext4 bsdtar")
    with disposable(root, w) as copy:
        lab = Lab(copy)
        show(copy, "pacman -S --noconfirm scud-tool scud-unrelated 2>&1; tail -20 /var/log/pacman.log")
        show(copy, "pacman -Su -- scud-lib scud-tool </dev/null 2>&1")
        show(copy, "pacman -Sup --print-format '%r %n %v %f' -- scud-lib scud-tool 2>&1")
        show(copy, "rm /usr/share/scud-lib/version; pacman -Qk scud-lib; pacman -Qkq scud-lib scud-tool; pacman -Qkk scud-tool; pacman -Slq | grep scud")
        show(copy, "pacman -D --asdeps scud-unrelated; echo y | pacman -Su -- scud-lib scud-tool scud-unrelated; pacman -Qe | grep scud")
        lab.package("scud-lib","2-1"); lab.package("scud-later","1-1"); lab.package("scud-tool","2-1","depend = scud-later"); lab.publish()
        show(copy, "mkdir -p /usr/share/scud-later; echo mine > /usr/share/scud-later/version; pacman -Su -- scud-unrelated </dev/null; pacman -Su --noconfirm -- scud-unrelated; tail -8 /var/log/pacman.log")
        show(copy, "pacman -Qlpq /srv/lab/scud-later-1-1-any.pkg.tar.zst; pacman -Qqo /usr/share/scud-later/version /usr/share/scud-lib/version /etc; pacman -Qlpq /srv/lab/scud-later-1-1-any.pkg.tar.zst | pacman -Qqo -")
        show(copy, "rm -r /usr/share/scud-later")
        (copy/"etc/pacman.d/hooks").mkdir(exist_ok=True); h=copy/"etc/pacman.d/hooks/waiting.hook"; h.write_text(WAITING_HOOK)
        show(copy, "pacman -Su --noconfirm > /root/o 2>&1 & p=$!; while ! pgrep -x sleep; do sleep 0.1; done; kill -9 $p; cat /root/o; tail -5 /var/log/pacman.log; rm /var/lib/pacman/db.lck")
        h.write_text(WAITING_HOOK.replace("/usr/bin/sleep 600","/usr/bin/false\nAbortOnFail"))
        show(copy, "pacman -Su --noconfirm; echo $?; tail -5 /var/log/pacman.log; ls /var/lib/pacman"); h.unlink()
        # mid package, damaged records
        big = "x"*200_000_000
        lab.package("scud-big","1-1", files={"usr/share/scud-big/data": big}); lab.package("scud-after","1-1","depend = scud-big"); lab.publish()
        show(copy, "pacman -Suy --noconfirm >/dev/null 2>&1; pacman -Sw --noconfirm scud-after >/dev/null; pacman -S --noconfirm scud-after > /root/o 2>&1 & p=$!; while [ ! -e /usr/share/scud-big ]; do :; done; kill -9 $p; ls -la /usr/share/scud-big /var/lib/pacman/local | tail -8;  ls -la /var/lib/pacman/local/scud-big*; tail -5 /var/log/pacman.log; rm /var/lib/pacman/db.lck; pacman -Qi scud-big; pacman -Qi > /dev/null; pacman -Q | grep big; pacman -S --noconfirm scud-after; pacman -Qk scud-big")
        show(copy, ": > $(ls -d /var/lib/pacman/local/scud-lib-*)/desc; pacman -Qi scud-lib; pacman -Qi | grep -c '^Name'; ls /var/lib/pacman/local | wc -l; pacman -Q | grep scud; pacman -S --noconfirm scud-lib")
    with disposable(root, w) as copy:
        lab = Lab(copy)
        lab.package("scud-fill","1-1", script="post_install() {\n head -c 100M /dev/zero > /opt/full/filler\n}\n")
        lab.package("scud-room","1-1","depend = scud-fill", files={"opt/full/room": "x"*3_000_000})
        lab.package("scud-huge","1-1", files={"opt/full/huge": "x"*40_000_000}); lab.publish()
        m = "mkdir -p /opt/full; mount -t tmpfs -o size=20m tmpfs /opt/full; "
        show(copy, m+"pacman -S --noconfirm scud-huge; echo $?; pacman -S --noconfirm scud-room; echo $?; tail -5 /var/log/pacman.log; pacman -Q | grep scud; pacman -Qk scud-room; ls -la /opt/full")
        show(copy, "mount -t tmpfs -o size=1m tmpfs /var/cache/pacman/pkg; pacman -Sw --noconfirm scud-huge jq; echo $?", network=True)
        show(copy, "sed -i 's|file:///srv/lab|http://127.0.0.1:9/|' /etc/pacman.conf; pacman -Sw --noconfirm scud-huge; echo $?; pacman -Sy; mount -t tmpfs -o size=1m tmpfs /var/lib/pacman/sync; pacman -Sy; echo $?", network=True)
