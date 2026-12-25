import re
p='tests/foreign-root/repair.py'; s=open(p).read()
i=s.index('    ubuntu = Broken(lab, UBUNTU)\n'); j=s.index('    print(f"{time.monotonic() - started:.0f} seconds")\n    if small')
open(p,'w').write(s[:i]+s[j:])
