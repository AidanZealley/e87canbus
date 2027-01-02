#!/bin/bash
# Builds the hub and installs it on a Raspberry Pi 4 over SSH. docs/hub-setup.md explains how to
# prepare the Pi.
#
#   scripts/install-hub.sh pi@car-hub.local                   asks what it needs, or updates a hub
#   scripts/install-hub.sh pi@car-hub.local car "E87 130i"    sets its role and name without asking
set -euo pipefail
cd "$(dirname "$0")/.."

# What the program is called. On the Pi, its service, user and every file it has are named after it.
# Changing this does not remove a hub installed under the old name.
hub=cancraft-hub

pi=${1:-}
role=${2:-}
name=${3:-}
if [[ -z $pi || ( $# -ne 1 && $# -ne 3 ) ]]; then
    echo "Usage: $0 user@address [car|bench \"Name shown in the app\"]" >&2
    exit 2
fi

on_pi() { ssh -o BatchMode=yes -o ConnectTimeout=5 "$pi" "$@" </dev/null; }

started() { on_pi cat /proc/sys/kernel/random/boot_id 2>/dev/null; }

wait_for_restart() {
    echo "Waiting for the Pi to restart"
    local now
    for _ in $(seq 60); do
        sleep 3
        if now=$(started) && [[ $now != "$1" ]]; then
            return
        fi
    done
    echo "The Pi did not come back within a few minutes." >&2
    exit 1
}

if ! on_pi true; then
    echo "Cannot sign in to $pi with a key. If its password works, run: ssh-copy-id $pi" >&2
    exit 1
fi

files=$(mktemp -d)
trap 'rm -rf "$files"' EXIT

if [[ -z $role ]] && on_pi cat "/etc/$hub.toml" >"$files/hub.toml" 2>/dev/null; then
    echo "Updating the hub, which keeps its settings:"
    sed 's/^/  /' "$files/hub.toml"
else
    while [[ ! $role =~ ^(car|bench)$ ]]; do
        read -rp "Will this hub be in the car or on the bench? [car/bench] " role
    done
    allowed='^[A-Za-z0-9][A-Za-z0-9 ._-]*$'
    while [[ ! $name =~ $allowed ]]; do
        if [[ $role == car ]]; then
            read -rp "Which car is it in? The app shows this, such as E87 130i: " name
        else
            read -rp "What should the app call it, such as Bench? " name
        fi
    done
    printf 'name = "%s"\nrole = "%s"\n' "$name" "$role" >"$files/hub.toml"
fi

target=aarch64-unknown-linux-musl
echo "Building the hub"
rustup target add "$target"
# Rust's own linker, so no other tools are needed.
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
    cargo build --release -p "$hub" --target "$target"
cp crates/hub/pi/* "$files"
cp "${CARGO_TARGET_DIR:-target}/$target/release/$hub" "$files/hub"

unlocked=
while true; do
    before=$(started)
    on_pi "rm -rf /tmp/$hub && mkdir /tmp/$hub"
    scp -q -o BatchMode=yes "$files"/* "$pi:/tmp/$hub/"
    result=0
    # With a terminal, because the Pi may ask for a password.
    ssh -t "$pi" sudo sh "/tmp/$hub/setup.sh" "$hub" || result=$?
    case $result in
    0) break ;;
    75)
        if [[ -n $unlocked ]]; then
            echo "The card could not be unlocked." >&2
            exit 1
        fi
        unlocked=yes
        wait_for_restart "$before"
        ;;
    *) exit "$result" ;;
    esac
done
wait_for_restart "$before"

echo
echo "Checking the hub"
sleep 5
ready=yes
if [[ $(on_pi systemctl is-active "$hub" || true) != active ]]; then
    echo "  The hub is not running. On the Pi, see: sudo journalctl -u $hub"
    ready=no
fi
if [[ $(on_pi findmnt --noheadings --output FSTYPE /) != overlay ]]; then
    echo "  The card is not locked, so losing power could damage it."
    ready=no
fi
for bus in kcan ptcan fcan; do
    if [[ $(on_pi ip -details link show "$bus" 2>/dev/null || true) == *,UP*LISTEN-ONLY* ]]; then
        echo "  $bus is listening"
    else
        echo "  $bus is not listening. Check that both CAN boards are seated."
        ready=no
    fi
done
[[ $ready == yes ]] || exit 1
echo "Ready. Connect the Pi to the laptop with one USB-C cable, and the app finds it"
