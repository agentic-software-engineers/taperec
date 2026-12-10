#!/usr/bin/env bash
# Probe: counts lost keystrokes per event path and pace: key-probe.sh HELPER FIXTURE ROUNDS
set -euo pipefail
export LC_ALL=en_US.UTF-8
helper=$1 fixture=$2 rounds=$3
log=/tmp/taperec-fixture.log
rm -f "$log"
"$fixture" &
trap 'kill $! 2>/dev/null || true' EXIT
for _ in $(seq 80); do grep -qx ready "$log" 2>/dev/null && break; sleep 0.25; done
for _ in $(seq 80); do [ "$("$helper" focus taperec-fixture)" = true ] && break; sleep 0.25; done
line=$(printf '%b' "$(printf '\\%03o' $(seq 32 126))")"éüß€x"
count=0
for tap in hid session pid; do
  for pace in 30 50; do
    lost=0 bad=0
    for r in $(seq "$rounds"); do
      TAPEREC_TAP=$tap "$helper" type "$line" "$pace"
      TAPEREC_TAP=$tap "$helper" key return
      count=$((count + 1))
      for _ in $(seq 40); do [ "$(grep -c '^entered ' "$log")" -ge "$count" ] && break; sleep 0.25; done
      got=$(grep '^entered ' "$log" | sed -n "${count}p"); got=${got#entered }
      if [ "$got" != "$line" ]; then
        lost=$((lost + ${#line} - ${#got})); bad=$((bad + 1))
        echo "  $tap/$pace round $r: $got"
      fi
    done
    echo "RESULT tap=$tap pace=${pace}ms rounds=$rounds lines-with-loss=$bad characters-lost=$lost"
  done
done
