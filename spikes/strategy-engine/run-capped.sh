#!/bin/bash
# usage: run-capped.sh MAX_MB cmd...   Kills cmd if its RSS exceeds MAX_MB; prints the peak.
max=$1; shift
"$@" & pid=$!; peak=0
while kill -0 $pid 2>/dev/null; do
  r=$(( $(ps -o rss= -p $pid 2>/dev/null || echo 0) / 1024 ))
  (( r > peak )) && peak=$r
  if (( r > max )); then kill -9 $pid; echo "KILLED: ${r}MB > ${max}MB"; break; fi
  sleep 0.05
done
wait $pid; rc=$?; echo "(peak RSS ${peak}MB, exit $rc)"
