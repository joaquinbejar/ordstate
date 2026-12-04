#!/usr/bin/env bash
# Reproducible multi-target libFuzzer campaign runner for ordstate.
#
# Runs all 5 fuzz targets with sanitizers, stores corpus outside the published
# crates, minimizes corpus after each run, and optionally collects coverage.
#
# Usage:
#   bash scripts/run_fuzz_campaign.sh [--seconds 14400] [--corpus-dir /tmp/ordstate-fuzz-corpus] [--coverage]

set -euo pipefail

SECONDS_PER_TARGET=14400
CORPUS_ROOT="/tmp/ordstate-fuzz-corpus"
RUN_COVERAGE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --seconds)
      SECONDS_PER_TARGET="$2"
      shift 2
      ;;
    --corpus-dir)
      CORPUS_ROOT="$2"
      shift 2
      ;;
    --coverage)
      RUN_COVERAGE=1
      shift
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

TARGETS=(
  fuzz_venue_apply
  fuzz_client_apply
  fuzz_ffi_venue
  fuzz_ffi_client
  fuzz_replay_codec
)

COMMIT="$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
mkdir -p "${CORPUS_ROOT}"

echo "=== ordstate fuzz campaign ==="
echo "commit:             ${COMMIT}"
echo "seconds_per_target: ${SECONDS_PER_TARGET}"
echo "corpus_root:        ${CORPUS_ROOT}"
echo "targets:            ${TARGETS[*]}"
echo ""

for target in "${TARGETS[@]}"; do
  t_corpus="${CORPUS_ROOT}/${target}"
  mkdir -p "${t_corpus}"
  echo "--- Running ${target} (${SECONDS_PER_TARGET}s) ---"
  cargo +nightly fuzz run "${target}" "${t_corpus}" -- -max_total_time="${SECONDS_PER_TARGET}"
  echo "--- Minimizing corpus for ${target} ---"
  cargo +nightly fuzz cmin "${target}" "${t_corpus}"
  if [[ "${RUN_COVERAGE}" -eq 1 ]]; then
    echo "--- Collecting coverage for ${target} ---"
    cargo +nightly fuzz coverage "${target}" "${t_corpus}"
  fi
done

echo ""
echo "=== Fuzz campaign completed with 0 crashes across all ${#TARGETS[@]} targets (${COMMIT}) ==="
