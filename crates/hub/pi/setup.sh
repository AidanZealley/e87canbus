#!/bin/sh
# Turns a stock Raspberry Pi OS Lite into a hub. Run by scripts/install-hub.sh, as root, on the Pi,
# with the name that the program, service and its files have there.
# Every step leaves the same result however often it runs.
#
# Exits with 75 when it has to be run again after the restart it starts.
set -eu
hub=$1
cd "$(dirname "$0")"

boot=/boot/firmware

restart() {
    # Later, so that whoever ran this hears how it went.
    systemd-run --quiet --on-active=2 systemctl reboot
}

if ! grep -q "Raspberry Pi 4" /proc/device-tree/model; then
    echo "This is not a Raspberry Pi 4." >&2
    exit 1
fi

# An installed hub ignores changes to its card, so let it keep them while it is set up.
if [ "$(findmnt --noheadings --output FSTYPE /)" = overlay ]; then
    echo "Unlocking the card. The Pi restarts first."
    raspi-config nonint do_overlayfs 1
    restart
    exit 75
fi
raspi-config nonint do_overlayfs 1
mount -o remount,rw "$boot"

missing=
for package in nftables overlayroot rpi-usb-gadget; do
    dpkg-query --show --showformat='${Status}' "$package" 2>/dev/null |
        grep -q "ok installed" || missing="$missing $package"
done
if [ -n "$missing" ]; then
    echo "Installing$missing"
    apt-get update
    # shellcheck disable=SC2086 # one word per package
    DEBIAN_FRONTEND=noninteractive apt-get install --yes $missing
fi

echo "Setting up the CAN boards"
# Replaces what an earlier run added, and leaves everything else alone.
sed "/^# $hub: start\$/,/^# $hub: end\$/d" "$boot/config.txt" >"$boot/config.new"
{
    echo "# $hub: start"
    cat config.txt
    echo "# $hub: end"
} >>"$boot/config.new"
sync -f "$boot/config.new"
mv "$boot/config.new" "$boot/config.txt"
install -m 644 can.rules "/etc/udev/rules.d/80-$hub.rules"

echo "Setting up the hub"
install -m 644 hub.toml "/etc/$hub.toml"
install -m 644 hub.nft "/etc/$hub.nft"
# Replaced in one step, because the old one may be running.
install -m 755 hub "/usr/local/bin/$hub.new"
mv "/usr/local/bin/$hub.new" "/usr/local/bin/$hub"
sed "s/@hub@/$hub/g" hub.service >"/etc/systemd/system/$hub.service"
systemctl daemon-reload
systemctl enable --quiet "$hub"

echo "Setting up networking over the USB cable"
# Otherwise the Pi makes up a new address each time it starts, and a Mac treats it as a new device.
serial=$(tr -d '\0' </proc/device-tree/serial-number | tail -c 10 | sed 's/../:&/g')
echo "options g_ether host_addr=02$serial dev_addr=06$serial" >"/etc/modprobe.d/$hub.conf"
# Turning it on again would cut off whoever is connected over the cable.
systemctl is-enabled --quiet rpi-usb-gadget-ics || rpi-usb-gadget on

echo "Locking the card, so that losing power cannot damage it"
raspi-config nonint do_overlayfs 0
if ! grep -q overlayroot=tmpfs "$boot/cmdline.txt"; then
    echo "The card could not be locked." >&2
    exit 1
fi
# The check at each start writes to the card, however little, and a locked card never needs it.
grep -q fsck.mode=skip "$boot/cmdline.txt" || sed -i '1s/$/ fsck.mode=skip/' "$boot/cmdline.txt"
sync
restart
