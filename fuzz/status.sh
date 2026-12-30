#!/usr/bin/env bash
# Print per-target campaign status for run-fuzz.sh runs.
#
# Usage: status.sh [TARGET ...]     (defaults to all fuzz/fuzz_targets/*.rs)
#       FUZZ_BUDGET=<seconds> status.sh   (budget for remaining-time math)
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
budget=${FUZZ_BUDGET:-18000}
if [[ ! $budget =~ ^[0-9]+$ ]]; then
  echo "status: FUZZ_BUDGET must be a non-negative integer, got '$budget'" >&2
  exit 2
fi
if (($#)); then
  targets=("$@")
else
  targets=()
  for target_file in "$root"/fuzz/fuzz_targets/*.rs; do
    [ -e "$target_file" ] || continue
    target_name=${target_file##*/}
    targets+=("${target_name%.rs}")
  done
  if ((${#targets[@]} == 0)); then
    echo "status: no fuzz targets found under $root/fuzz/fuzz_targets" >&2
    exit 2
  fi
fi

# Linux `comm` truncates process names to 15 bytes, so `pgrep -x` misses longer
# targets; count workers by the full argv[0] basename from /proc instead.
count_workers() {
  local target=$1 proc argv0 count=0
  for proc in /proc/[0-9]*; do
    [ -r "$proc/cmdline" ] || continue
    IFS= read -r -d '' argv0 <"$proc/cmdline" 2>/dev/null || continue
    [[ $argv0 == "$target" || ${argv0##*/} == "$target" ]] || continue
    count=$((count + 1))
  done
  printf '%d\n' "$count"
}

total_execs=0
for t in "${targets[@]}"; do
  acc=$(cat "$root/fuzz/.runs/$t/accumulated" 2>/dev/null || echo 0)
  remaining=$((budget > acc ? budget - acc : 0))
  if [[ -d /proc ]]; then
    workers=$(count_workers "$t")
  else
    workers=$(pgrep -cx "$t" 2>/dev/null)
  fi
  workers=${workers:-0}

  execs=0
  latest=""
  latest_gen=-1
  latest_w=-1
  for log in "$root"/fuzz/logs/"$t"-g*-w*.log; do
    [ -e "$log" ] || continue
    base=${log##*/}
    gen=${base#"$t"-g}
    gen=${gen%%-w*}
    w=${base#*-w}
    w=${w%.log}
    if [[ $gen =~ ^[0-9]+$ && $w =~ ^[0-9]+$ ]] &&
      (( gen > latest_gen || (gen == latest_gen && w > latest_w) )); then
      latest=$log
      latest_gen=$gen
      latest_w=$w
    fi
    n=$(grep -aoE '^#[0-9]+' "$log" | tail -1 | tr -d '#')
    [ -n "${n:-}" ] && execs=$((execs + n))
  done
  cov=""
  if [ -n "$latest" ]; then
    cov=$(grep -aoE 'cov: [0-9]+ ft: [0-9]+' "$latest" 2>/dev/null | tail -1)
  fi
  corpus_n=$(ls "$root/fuzz/corpus/$t" 2>/dev/null | wc -l)
  corpus_sz=$(du -sh "$root/fuzz/corpus/$t" 2>/dev/null | cut -f1)
  arts=$(find "$root/fuzz/artifacts/$t" -type f 2>/dev/null | wc -l)

  state=stopped
  ((workers > 0)) && state=running
  ((remaining == 0)) && state=done
  ((arts > 0)) && state="$state+ARTIFACTS"
  printf '%s: %s workers=%d acc=%ds rem=%ds execs=%d %s corpus=%s(%s) artifacts=%d\n' \
    "$t" "$state" "$workers" "$acc" "$remaining" "$execs" "${cov:-}" \
    "${corpus_n:-0}" "${corpus_sz:-?}" "$arts"
  total_execs=$((total_execs + execs))
done
echo "total_execs=$total_execs"
if command -v free >/dev/null 2>&1; then
  free -g | sed -n '2p'
fi
