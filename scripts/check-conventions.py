"""Validate a commit message or standalone PR title without rewriting it."""
import argparse
from pathlib import Path
import re

TYPE = r"(?:feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)"
SUBJECT = re.compile(rf"{TYPE}\([a-z0-9]+(?:-[a-z0-9]+)*\): (?P<description>\S(?:.*\S)?)")
TICKET = re.compile(r" \[[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\]$")
COAUTHOR = re.compile(r"^\s*co-authored-by\s*:", re.IGNORECASE | re.MULTILINE)


def valid_subject(title):
    if len(title.splitlines()) != 1 or title != title.strip():
        return False
    # Strip one well-formed suffix first; never accept a ticket as the description.
    match = SUBJECT.fullmatch(TICKET.sub("", title))
    if not match:
        return False
    # Reserve ticket-like brackets but allow ordinary text such as [usage notes].
    return not re.search(r"\[(?:\s*\]|[A-Z][A-Z0-9]*[-_\]]|[^\[\]]*\d)", match["description"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--message-file", type=Path)
    source.add_argument("--title")
    args = parser.parse_args()
    try:
        text = args.title if args.title is not None else args.message_file.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as exc:
        parser.exit(2, f"ERROR reading message: {exc}\n")
    subject = text if args.title is not None else text.partition("\n")[0]
    if not valid_subject(subject):
        parser.exit(1, "ERROR: expected type(scope): message with optional trailing [TICKET-ID]\n")
    if COAUTHOR.search(text):
        parser.exit(1, "ERROR: Co-authored-by trailers are not allowed.\n")


if __name__ == "__main__":
    main()
