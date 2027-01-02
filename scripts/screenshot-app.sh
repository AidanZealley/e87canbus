#!/usr/bin/env bash
# Runs the app against a simulated hub on a virtual display and saves a picture of it, so a
# change can be looked at on a machine with no screen.
#
#   scripts/screenshot-app.sh out.png            the first page
#   scripts/screenshot-app.sh out.png steps.txt  after driver commands, one per line
#
# LOOK=dark uses the dark look. SIZE=1440x900 changes the window size. HUB=busy uses a full car's worth of traffic,
# and HUB=bench only our modules.
#
# A step of `picture other.png` saves one more picture, and `sleep 2` waits.
# Driver commands such as `click label:Traffic` are described at gpui-kit.com/docs/driver.md.
set -euo pipefail
cd "$(dirname "$0")/.."
picture=$(realpath -m "${1:?usage: screenshot-app.sh out.png [steps.txt]}")
steps=${2:-/dev/null}

cargo build --quiet --package cancraft-hub --package cancraft-app --features cancraft-app/driver
bin=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/debug
port=$((20000 + RANDOM % 20000))

if [ "${HUB:-simulated}" = busy ]; then
    cargo build --quiet --package cancraft-app --features cancraft-app/driver --example busy-hub
    "$bin/examples/busy-hub" "127.0.0.1:$port" >/dev/null &
elif [ "${HUB:-simulated}" = bench ]; then
    "$bin/cancraft-hub" --simulate --bench --listen "127.0.0.1:$port" >/dev/null &
else
    "$bin/cancraft-hub" --simulate --listen "127.0.0.1:$port" >/dev/null &
fi
hub=$!
# Its own settings folder, so it neither uses nor changes yours.
XDG_CONFIG_HOME=$(mktemp -d)
export XDG_CONFIG_HOME
mkdir "$XDG_CONFIG_HOME/cancraft"
echo "appearance = '${LOOK:-light}'" >"$XDG_CONFIG_HOME/cancraft/app.toml"
trap 'kill $hub 2>/dev/null || true; rm -rf "$XDG_CONFIG_HOME"' EXIT

export bin port picture steps GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=${SIZE:-1280x800}
xvfb-run --auto-servernum --server-args="-screen 0 ${SIZE:-1280x800}x24" bash -c '
    {
        sleep 3
        while read -r command rest; do
            case $command in
                # The driver cannot take pictures on Linux.
                picture) sleep 0.7; import -window root "$rest" ;;
                sleep) sleep "$rest" ;;
                *) echo "$command $rest" ;;
            esac
        done <"$steps"
        sleep 2
        import -window root "$picture"
    } |
        "$bin/cancraft-app" --hub "127.0.0.1:$port" 2> >(grep -v MESA >&2)'
echo "$picture"
