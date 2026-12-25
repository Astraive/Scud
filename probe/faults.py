import sys, tempfile, shutil, traceback, subprocess
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"tests/arch-root"))
from arch_root import disposable, load, prepare
import faults, updates, lifecycle
steps = [getattr(m, n) for m, n in ((m, n) for m in (faults, updates, lifecycle) for n in sys.argv[2:] ) if hasattr(m, n)] or [*faults.STEPS, updates.interrupted, lifecycle.refusals, lifecycle.failures, lifecycle.interruptions]
bad = []
with tempfile.TemporaryDirectory() as w:
    w = Path(w); root = prepare(load(), w); shutil.copy2(sys.argv[1], root/"opt/scud")
    for step in steps:
        try:
            with disposable(root, w) as copy:
                step(copy)
        except (Exception, SystemExit) as e:
            traceback.print_exc(); bad.append(step.__name__)
            if isinstance(e, subprocess.CalledProcessError): print(e.stdout, e.stderr)
print("BAD", bad); sys.exit(bool(bad))
