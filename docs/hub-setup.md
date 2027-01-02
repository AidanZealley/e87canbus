# Setting up a hub

Turns a Raspberry Pi 4 with the two CAN boards into a hub, from a Mac. It takes about half an hour,
mostly waiting. You do it once per hub, for example once for the car and once for the bench.

Do all of this at a desk. The hub goes near the car only at the end.

## You need

- The Raspberry Pi 4 with both CAN boards fitted, as in [hardware/hub.md](hardware/hub.md).
- A microSD card of 8 GB or more and a way to plug it into the Mac.
- The Pi's own USB-C power supply, for the setup only.
- Wi-Fi with internet access, for the setup only.
- [Rust](https://rustup.rs) on the Mac, which you already have if you build the app.

## 1. Write the card

1. Install [Raspberry Pi Imager](https://www.raspberrypi.com/software/) and open it.
2. Choose **Raspberry Pi 4**, then under **Raspberry Pi OS (other)** choose **Raspberry Pi OS Lite
   (64-bit)**, then your card. Everything on the card is erased.
3. When asked about settings, fill in:
   - **Hostname:** `car-hub` or `bench-hub`. This becomes the hub's address, so two hubs need
     different names.
   - **Username and password:** anything you will remember. This guide uses `pi`.
   - **Wi-Fi:** your network's name and password.
   - **SSH:** turn it on and choose **public key**. Paste in the line that this prints in Terminal:

     ```sh
     [ -f ~/.ssh/id_ed25519 ] || ssh-keygen -t ed25519 -N "" -f ~/.ssh/id_ed25519; cat ~/.ssh/id_ed25519.pub
     ```

4. Write the card, put it in the Pi, and plug in the Pi's power supply.

After about two minutes this should print `car-hub`. Answer `yes` if it asks about a new key.

```sh
ssh pi@car-hub.local hostname
```

## 2. Install the hub

In the folder with this repository:

```sh
scripts/install-hub.sh pi@car-hub.local
```

It asks two things:

- **Car or bench.** This matters: a hub in the car never repeats messages or plays recordings, because
  the car is there to speak for itself. On a bench hub the app can pretend to be the car.
- **Its name**, which the app shows at the top left. For a car, use the car, such as `E87 130i`.

It may ask for the Pi's password. It builds the hub on the Mac, sets up the Pi and restarts it, then
checks the result. The end should look like this:

```text
  kcan is listening
  ptcan is listening
  fcan is listening
Ready. Connect the Pi to the laptop with one USB-C cable, and the app finds it
```

Keep the Pi powered until then. It is the only time that losing power can do harm.

If it stops part of the way, run the same command again. It picks up safely.

## 3. Use one cable

1. Unplug the power supply. Connect the Pi's USB-C port to the Mac. That cable now carries both power
   and data.
2. Open the app. After about a minute it finds the hub by itself.

The hub's name should appear at the top left. The Car page should say that it is "In the car" or
"Bench", and "Listen only" beside all three buses. They count no frames until they are wired to
something that is talking.

### If the app does not find it

Every hub has the same address on its cable, `10.12.194.1`, and the app keeps trying it.

- **It says "Plug in a hub".** Nothing answers there. Wait a minute, try another cable, as some only
  carry power, and look for a new network in the Mac's **System Settings**, **Network**. Then make sure
  that CANcraft is allowed in **Privacy & Security**, **Local Network**.
- **It says "The hub is not answering".** The Pi is there but its hub is not. See "Something is wrong"
  below.
- **The Mac shares its internet connection over that cable.** The hub then has another address. Click
  the name at the top left and enter the hub's own name, such as `car-hub.local`.

If the Pi keeps restarting, the laptop's port is not giving enough power. Try another port, or a
powered USB hub between them.

## 4. Before the car

Read "Before connecting it to the car" in [hardware/hub.md](hardware/hub.md). The terminators must be
off.

## Later

- **Updating.** Connect the Pi and run the same install command. It keeps the name and role, and
  restarts twice, because the card has to be unlocked first.
- **Changing the name.** Add the role and new name to the command:
  `scripts/install-hub.sh pi@car-hub.local car "E87 130i"`.
- **Losing power.** You can unplug it at any moment. Once installed, the Pi never writes to its card:
  changes stay in memory and are forgotten when it loses power. That includes anything you change on
  it by hand.
- **Who can connect.** The hub has no password, so it answers only over the USB cable. On Wi-Fi, anyone
  on the network could send to the car. To allow it anyway, such as for a bench, add `"wlan0"` in
  `crates/hub/pi/hub.nft` and install again.
- **Something is wrong.** On the Pi, `sudo journalctl -u cancraft-hub` shows what the hub said since
  it started.
- **Failures that do not matter.** The Pi may list `systemd-remount-fs` as failed, and swap as not
  started. Both want to write to the card, which is locked.

| Message | Meaning |
|---|---|
| `Cannot sign in to … with a key` | The Pi is off, still starting, on another network, or does not have your key |
| `kcan is not listening` | That board was not found. Turn the power off, reseat both boards and check the jumpers |
| `The Pi did not come back` | Wait another minute and run the command again |
