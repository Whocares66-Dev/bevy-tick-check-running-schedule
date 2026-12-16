#!/usr/bin/env bash
# Run both scenes for each variant and print what the probes saw.
#
# usage: scripts/repro.sh [VARIANT...]   (default: baseline fix)
#        VARIANT is baseline or fix
# env:   SCENES (default "world app")
#
# A binary exits 0 when every probe saw what was created before its first run
# and 1 when one saw nothing. The script exits 0 when the baseline exits 1 and
# the fix exits 0 in every scene run.
set -euo pipefail

cd "$(dirname "$0")/.."
if [ $# -eq 0 ]; then set -- baseline fix; fi
VARIANTS=("$@")
SCENES="${SCENES:-world app}"

packages=()
for variant in "${VARIANTS[@]}"; do packages+=(-p "repro-$variant"); done
cargo build --release "${packages[@]}"

mkdir -p results
STAMP="$(date +%Y%m%d-%H%M%S)"

expected=0
printf '\n%-10s %-6s %7s %7s %5s\n' variant scene probes wrong exit
for variant in "${VARIANTS[@]}"; do
  for scene in $SCENES; do
    log="results/$STAMP-$variant-$scene.log"
    status=0
    "./target/release/repro-$variant" --scene "$scene" >"$log" 2>&1 || status=$?
    probes="$(grep -c -E '   (ok|WRONG)$' "$log" || true)"
    wrong="$(grep -c -E '   WRONG$' "$log" || true)"
    printf '%-10s %-6s %7d %7d %5d\n' "$variant" "$scene" "$probes" "$wrong" "$status"
    case "$variant" in
      baseline) [ "$status" -eq 1 ] || expected=1 ;;
      *) [ "$status" -eq 0 ] || expected=1 ;;
    esac
  done
done
echo "logs: results/$STAMP-*.log"
exit "$expected"
