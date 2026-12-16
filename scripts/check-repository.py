"""Check Git's proposed snapshot, not unstaged files or local ticket data."""
import json
import os
from pathlib import PurePosixPath
import posixpath
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

PRIVATE = {
    "publication-ledger.json", "publication-ledger.lock", "backlog-audit.json",
    "backlog-creation-ledger.json", "backlog-dependency-graph.md",
    "backlog-inventory.md", "backlog-requirement-traceability.md", "issue.json",
}
LINK = re.compile(r"\[[^\]]*\]\(([^\s)]+)(?:\s+\"[^\"]*\")?\)")


def local_links(text):
    """Scud uses inline links. Ignore ordinary fenced examples and inline code."""
    fence = None
    for line in text.splitlines():
        stripped = line.lstrip()
        if fence:
            if re.fullmatch(fence[0] + "{" + str(len(fence)) + ",}", stripped.rstrip()):
                fence = None
        elif opening := re.match(r"`{3,}|~{3,}", stripped):
            fence = opening[0]
        else:
            for target in LINK.findall(re.sub(r"(`+).*?\1", "", line)):
                url = urlsplit(target.strip("<>"))
                if not url.scheme and not url.netloc and url.path:
                    yield unquote(url.path)


def check_index():
    paths = {PurePosixPath(".")}
    docs = {}
    for entry in subprocess.check_output(["git", "ls-files", "--stage", "-z"]).split(b"\0"):
        if not entry:
            continue
        metadata, name = entry.split(b"\t", 1)
        mode, oid, stage = metadata.split()
        path = PurePosixPath(os.fsdecode(name))
        if stage != b"0" or mode not in (b"100644", b"100755"):
            yield f"{path}: expected a resolved regular file, not a symlink or submodule"
        elif ".issues" in path.parts or path.name in PRIVATE:
            yield f"{path}: local backlog data must not be committed"
        else:
            paths.add(path)
            paths.update(path.parents)
            if path.suffix.lower() in {".json", ".md"}:
                docs[path] = oid.decode("ascii")

    # Recheck existing sources too: deleting a target may break an unchanged document.
    for path, oid in docs.items():
        blob = subprocess.check_output(["git", "cat-file", "blob", oid])
        try:
            text = blob.decode("utf-8")
            if path.suffix.lower() == ".json":
                json.loads(text)
            else:
                for target in local_links(text):
                    resolved = PurePosixPath(posixpath.normpath(path.parent / target))
                    if resolved not in paths:
                        yield f"{path}: missing or case-mismatched link: {target}"
        except ValueError as exc:
            yield f"{path}: {exc}"


if __name__ == "__main__":
    os.environ["GIT_NO_LAZY_FETCH"] = "1"
    result = subprocess.run(["git", "diff", "--cached", "--check", "--no-ext-diff", "--no-textconv"])
    errors = list(check_index())
    for error in errors:
        print("ERROR:", error, file=sys.stderr)
    sys.exit(bool(errors or result.returncode))
