#!/usr/bin/env sh
set -eu
for candidate in python3 python; do
    if "$candidate" -I -c 'import sys; sys.exit(sys.version_info < (3, 12))' >/dev/null 2>&1; then
        exec "$candidate" -I "$@"
    fi
done
echo "ERROR: Scud hooks require Python 3.12+ (python3 or python)." >&2
exit 1
