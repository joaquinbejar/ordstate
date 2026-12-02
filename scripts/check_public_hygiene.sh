#!/usr/bin/env bash
set -euo pipefail

# Checks public repository files for accidental leaks of private documentation
# paths or internal design tracking labels.
#
# Modes:
#   default  - generic pattern checks only (safe for CI)
#   --local  - also checks an untracked private token file if present locally

LOCAL_MODE=0
if [[ "${1:-}" == "--local" ]]; then
    LOCAL_MODE=1
fi

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

# Build patterns via concatenation so this script never self-matches.
PAT_PRIVATE_DIR='\.''doc/'
PAT_ADR='ADR'' [0-9]{4}'
PAT_DECISIONS='owner''-decisions'

ALLOWLIST_PRIVATE_DIR=(
    ".gitignore"
    "rules/global_rules.md"
)

is_allowlisted_private_dir() {
    local file="$1"
    for allowed in "${ALLOWLIST_PRIVATE_DIR[@]}"; do
        if [[ "$file" == "$allowed" ]]; then
            return 0
        fi
    done
    return 1
}

# Collect tracked + untracked non-ignored files (excludes git-ignored directories).
mapfile_compat() {
    FILES=()
    while IFS= read -r -d '' f; do
        FILES+=("$f")
    done < <(git ls-files -z --cached --others --exclude-standard)
}

mapfile_compat

FAILED=0

for file in "${FILES[@]}"; do
    [[ -f "$file" ]] || continue
    # Skip binary files.
    grep -Iq . "$file" 2>/dev/null || continue

    if ! is_allowlisted_private_dir "$file"; then
        if grep -En "$PAT_PRIVATE_DIR" "$file" >/dev/null 2>&1; then
            echo "HYGIENE ERROR: private directory reference in $file:" >&2
            grep -En "$PAT_PRIVATE_DIR" "$file" >&2
            FAILED=1
        fi
    fi

    if grep -En "$PAT_ADR" "$file" >/dev/null 2>&1; then
        echo "HYGIENE ERROR: internal ADR reference in $file:" >&2
        grep -En "$PAT_ADR" "$file" >&2
        FAILED=1
    fi

    if grep -En "$PAT_DECISIONS" "$file" >/dev/null 2>&1; then
        echo "HYGIENE ERROR: internal decisions reference in $file:" >&2
        grep -En "$PAT_DECISIONS" "$file" >&2
        FAILED=1
    fi
done

if [[ "$LOCAL_MODE" -eq 1 ]]; then
    TOKEN_FILE=".''doc/hygiene-tokens.txt"
    TOKEN_FILE="${TOKEN_FILE//\'/}"
    if [[ -f "$TOKEN_FILE" ]]; then
        while IFS= read -r token || [[ -n "$token" ]]; do
            [[ -z "$token" || "$token" == \#* ]] && continue
            for file in "${FILES[@]}"; do
                [[ -f "$file" ]] || continue
                grep -Iq . "$file" 2>/dev/null || continue
                if grep -Fn "$token" "$file" >/dev/null 2>&1; then
                    echo "HYGIENE ERROR: local private token '$token' in $file:" >&2
                    grep -Fn "$token" "$file" >&2
                    FAILED=1
                fi
            done
        done < "$TOKEN_FILE"
    fi
fi

if [[ "$FAILED" -ne 0 ]]; then
    exit 1
fi

echo "Public hygiene check passed (${#FILES[@]} files scanned)."
