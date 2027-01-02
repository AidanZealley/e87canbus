#!/usr/bin/env bash
# Temporary: finds where the app's tests crash on a Mac. Never merge this.
test=$1; shift
sudo DevToolsSecurity -enable || true
traced() {
    lldb --batch -o "settings set target.process.stop-on-exec false" \
        -o "process launch --stop-at-entry" -o "process handle SIGPIPE SIGCHLD -s false -n false -p true" \
        -o "continue" -k "thread list" -k "bt" -k "bt all" -k "quit 1" -- "$test" "$@"
}
crashed=0
echo "=== listing ports from many threads"
traced --ignored --nocapture temporary_ports || crashed=1
for round in 1 2 3 4 5 6; do
    echo "=== everything, round $round"
    traced || { crashed=1; break; }
done
for round in 1 2 3; do
    echo "=== everything, one at a time, round $round"
    traced --test-threads 1 || { crashed=1; break; }
done
echo "=== reports"
sleep 5
for report in ~/Library/Logs/DiagnosticReports/*.ips; do [ -f "$report" ] && head -c 60000 "$report"; done
echo "=== crashed: $crashed"
exit 1
