#!/bin/bash
# Emits the tail of a log file as GitHub error annotations (readable via the checks API).
# Usage: report-log.sh <logfile> [lines]
LOG="$1"; N="${2:-240}"
[ -f "$LOG" ] || { echo "::error::no log $LOG"; exit 0; }
tail -n "$N" "$LOG" | sed 's/\x1b\[[0-9;]*m//g' | split -l 40 - /tmp/zmf-chunk-
for c in /tmp/zmf-chunk-*; do
  msg=$(sed -e 's/%/%25/g' "$c" | awk '{printf "%s%%0A", $0}')
  echo "::error title=log $(basename "$c")::$msg"
done
rm -f /tmp/zmf-chunk-*
