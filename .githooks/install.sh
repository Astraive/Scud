#!/usr/bin/env sh
set -eu

cd "$(dirname "$0")/.."
if [ "$(git rev-parse --show-toplevel)" != "$(pwd -P)" ]; then
    echo "ERROR: run this installer from its Scud checkout." >&2
    exit 1
fi
case "$#:${1-}" in
    1:--status)
        git config --show-origin --get core.hooksPath || echo "Using Git's default hooks directory."
        ;;
    1:--uninstall)
        if [ "$(git config --local --get core.hooksPath || :)" = .githooks ]; then
            git config --local --unset core.hooksPath
        fi
        ;;
    0:)
        if current=$(git config --get core.hooksPath); then
            if [ "$current" != .githooks ]; then
                echo "ERROR: refusing to override an existing core.hooksPath." >&2
                exit 1
            fi
            exit 0
        fi
        for hook in "$(git rev-parse --git-path hooks)"/*; do
            case "$hook" in *.sample) continue ;; esac
            if [ -f "$hook" ] && [ -x "$hook" ]; then
                echo "ERROR: existing executable hooks; integrate manually." >&2
                exit 1
            fi
        done
        git config --local core.hooksPath .githooks
        ;;
    *) echo "Usage: sh .githooks/install.sh [--status|--uninstall]" >&2; exit 2 ;;
esac
