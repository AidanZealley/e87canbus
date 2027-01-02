#!/bin/sh
# Tests the hub against the Linux kernel's virtual CAN interfaces. Linux only, and asks for sudo.
#
# The tests run in a network of their own, which disappears with them, so no interface is left
# behind and no real one is touched.
set -eu
cd "$(dirname "$0")/.."

if [ "${1:-}" = --inside ]; then
    shift
    # The kernel's counters for this network, rather than for the computer's.
    mount -t sysfs sysfs /sys
    exec "$@"
fi

sudo modprobe vcan
runner="[\"sudo\", \"unshare\", \"--net\", \"--mount\", \"$PWD/scripts/test-can.sh\", \"--inside\"]"
exec cargo test -p cancraft-hub --test socketcan --config "target.'cfg(all())'.runner = $runner" \
    -- --ignored --test-threads=1
