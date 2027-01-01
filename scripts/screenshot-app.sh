#!/usr/bin/env bash
# Runs the app against a simulated hub on a virtual display and saves a picture of it, so a
# change can be looked at on a machine with no screen.
#
#   scripts/screenshot-app.sh out.png            the first page
#   scripts/screenshot-app.sh out.png steps.txt  after driver commands, one per line
#
# Driver commands such as `click label:Sniffer` are described at gpui-kit.com/docs/driver.md.
set -euo pipefail
cd "$(dirname "$0")/.."
picture=$(realpath -m "${1:?usage: screenshot-app.sh out.png [steps.txt]}")
steps=${2:-/dev/null}

cargo build --quiet --package e87-hub --package e87-app --features e87-app/driver
bin=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/debug
port=$((20000 + RANDOM % 20000))

"$bin/e87-hub" --simulate --listen "127.0.0.1:$port" >/dev/null &
hub=$!
trap 'kill $hub 2>/dev/null || true' EXIT

export bin port picture steps GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=${SIZE:-1280x800}
xvfb-run --auto-servernum --server-args="-screen 0 ${SIZE:-1280x800}x24" bash -c '
    { sleep 3; cat "$steps"; sleep 2; import -window root "$picture"; } |
        "$bin/e87-app" --hub "127.0.0.1:$port" 2> >(grep -v MESA >&2)'
echo "$picture"
