# Bringing up a module

From a new board to a working module on a desk, using a Mac. Nothing here has been done on a real
board yet, so each step says what should happen. If something else happens, stop there and note it.

Do the steps in order. Steps 1 to 6 need one board and its USB cable, and nothing connected to its
CAN or power terminals. The board itself is described in [module board](hardware/module-board.md).

## 1. Build

```sh
brew install platformio
pio run -d firmware -e button-pad      # or: -e steering
```

The first build downloads the ESP32 tools, several gigabytes. It ends with `SUCCESS`.

## 2. Plug in

Remove any microSD card and connect the board by USB only.

```sh
pio device list
```

A port should appear that was not there before, such as `/dev/cu.usbmodem...` or
`/dev/cu.wchusbserial...`, with `1A86` in its hardware ID. If none does, try another cable, as some
only carry power.

## 3. Flash

```sh
pio run -d firmware -e button-pad -t upload
```

It ends with `SUCCESS` and the board restarts. If it cannot connect, unplug the board, hold its boot
button (GPIO 0) while plugging it in, and try again. Then unplug it and plug it back in.

The app can do this too. Choose "Look for USB boards" on the left, open the board, choose its firmware
and install it. It asks first, naming the version on the board and the one in the built file, and
shows the board's debug log below. The app and `pio` cannot use the port at once, so stop looking for
USB boards before using `pio` again.

Flashing keeps saved settings. To erase them too, use `-t erase` and flash again.

## 4. Listen to it

```sh
pio device monitor -d firmware -e button-pad
```

Press the board's reset button if nothing appears. A new button pad says:

```text
button-pad 0.1.0 starting with nothing saved, so defaults, access 0
```

Access 0 is `listen`: it sends nothing on CAN and does not even acknowledge. The steering bench build
also repeats `bench: no road speed, would ask for nothing`.

## 5. Ask it something

Paste a line into the monitor and press Enter. The last four characters are a checksum, so a line
with a mistake in it is ignored.

| Paste | Asks | A new button pad answers |
|---|---|---|
| `>22F197*F794` | What are you? | `<62F197627574746F6E2D706164*30E6`, which is "button-pad" |
| `>22F100*04CA` | How are you? | `<62F1000101000100000105...` |
| `>220301*6148` | Supply voltage | `<620301` then hundredths of a volt: `04D2` is 12.34 V |

In "How are you?", the last two bytes before the `*` are faults and a counter that changes every
second. Faults add together:

| Faults | Button pad | Steering |
|---|---|---|
| `01` | Buttons not found | No road speed |
| `02` | CAN bus problem | Valve disconnected |
| `04` | Saved settings were damaged | Valve shorted |
| `08` | | Current does not match the target |
| `10` | | CAN bus problem |
| `20` | | Saved settings were damaged |

So `01` is right for a button pad with no buttons, three seconds after starting, and for a steering
module on a desk.

These lines change it. An answer starting `<7F` means it refused.

| Paste | Does |
|---|---|
| `>2E000101*32C4` | Allows our own modules' messages on CAN |
| `>2E000100*22E5` | Back to silent |
| `>31010201*9FEE` | Saves the settings in use. Without this a restart forgets them |
| `>1101*3D6C` | Restarts it |

## 6. Connect the buttons

1. Unplug USB. Wire the NeoTrellis as [module board](hardware/module-board.md) says, except SDA and
   SCL.
2. Plug in USB and measure the NeoTrellis's SDA and SCL against ground. **Both must be 3.3 V, not
   5 V.** Unplug again before connecting them.
3. Plug in USB and open the monitor. It should say `buttons: found`, and the faults should be `00`.
   Every button is dark, because none has anything to do.

**Which corner is button 1?** Paste these. They make button 1 green, button 2 blue and button 16
white:

```text
>2E02000100FF000000010100000000000000000000000007320201010000000000000000*A253
>2E0201010000FF0000010100000000000000000000000007320201000000000000000000*157D
>2E020F01FFFFFF0000010100000000000000000000000007320201000000000000000000*3D20
```

Button 1 should be in a corner, with button 2 beside it and button 16 in the opposite corner. Note
which way round the board has to be for button 1 to be top left.

**Do the keys bounce?** At `listen` every press flashes red and adds one line to the log, such as
`button 1: 0x732 was not sent`. Press button 1 fifty times, some quickly and some slowly, and count
the lines. More than fifty means the keys bounce for longer than the 40 ms the firmware allows. Fewer
means presses are being missed.

**Does it notice being unplugged?** Disconnect SDA. The log should say `buttons: stopped answering`,
and the faults should become `01` after three seconds. Reconnect it and the buttons should work again
within a few seconds.

**How much current does full white take?** Put a USB power meter in line, on a port that can supply at
least 1 A. Note the reading with the buttons dark, paste the lines below for all white, then
`>2E010080*B76C` for the brightest setting allowed. The estimate is 480 mA more than dark. Stop if
anything gets hot. Restart it without saving to go back.

```text
>2E020001FFFFFF0000010100000000000000000000000007320201000000000000000000*7814
>2E020101FFFFFF0000010100000000000000000000000007320201000000000000000000*E431
>2E020201FFFFFF0000010100000000000000000000000007320201000000000000000000*507F
>2E020301FFFFFF0000010100000000000000000000000007320201000000000000000000*CC5A
>2E020401FFFFFF0000010100000000000000000000000007320201000000000000000000*28C2
>2E020501FFFFFF0000010100000000000000000000000007320201000000000000000000*B4E7
>2E020601FFFFFF0000010100000000000000000000000007320201000000000000000000*00A9
>2E020701FFFFFF0000010100000000000000000000000007320201000000000000000000*9C8C
>2E020801FFFFFF0000010100000000000000000000000007320201000000000000000000*D9B8
>2E020901FFFFFF0000010100000000000000000000000007320201000000000000000000*459D
>2E020A01FFFFFF0000010100000000000000000000000007320201000000000000000000*F1D3
>2E020B01FFFFFF0000010100000000000000000000000007320201000000000000000000*6DF6
>2E020C01FFFFFF0000010100000000000000000000000007320201000000000000000000*896E
>2E020D01FFFFFF0000010100000000000000000000000007320201000000000000000000*154B
>2E020E01FFFFFF0000010100000000000000000000000007320201000000000000000000*A105
>2E020F01FFFFFF0000010100000000000000000000000007320201000000000000000000*3D20
```

## 7. Two modules on a CAN bus

A module alone on a bus cannot work: every CAN message needs another device to acknowledge it, and a
module or hub at `listen` does not. One board at `modules` with nothing else shows a CAN bus problem
within a few seconds. That is right, and clears by itself when another joins.

With a second board running the steering bench build:

1. Unplug both. Connect CAN-H to CAN-H, CAN-L to CAN-L, and the CAN grounds together.
2. Turn on both terminators. With both unpowered, CAN-H to CAN-L should measure about 60 ohms.
3. Plug both in, each with its own monitor. Add `--port` and the port from step 2 to choose between
   them.
4. Allow modules' messages on both with `>2E000101*32C4`. Neither should show its CAN fault.
5. Paste the button 1 and button 2 lines from step 6 into the button pad.
6. Press button 1. It goes dark for a moment, not red. Ask the steering module `>220100*170B`: the
   answer starts `<62010001`, curve 1. Button 2 puts it back to `<62010000`, off.
7. Unplug the steering module. After a few seconds the button pad shows a CAN bus problem, and a press
   flashes red. Plug it in again, allow its messages again, and both recover.

**Does the steering follow a road speed?** Without a car it hears none, so it asks for no current. A
bench hub can join the same bus through its K-CAN connector. Keep two terminators on in total.

1. In the app, allow the car's messages on K-CAN, which the Bench page leads to. Press **Start** there
   and choose a speed.
2. The steering module's page should show that speed, and its "No road speed" fault should clear. With
   a curve chosen, the current it asks for should fall as the speed rises.
3. Press **Jump to 0** from a high speed. The fault should come back and stay until the speed is back
   up, or until you stop for a few seconds and start again. No car can slow down that fast, so it must
   not be believed.

With an oscilloscope or a third device, also check that a board at `listen` leaves the bus completely
quiet, including while it starts. That is what makes it safe to connect to the car.

## 8. Before it goes in the car

- Turn off the terminator, and check with a multimeter that it is off.
- Confirm the supply range and add a fuse and transient protection, as in
  [module board](hardware/module-board.md).
- Set it back to `listen`, save, restart, and check that it says access 0.
- Raise it to `modules` or `car` only once it has been seen listening without trouble.

## Not possible yet

`cancraft` has no command for a module on USB. The app has a page for one, but it has not been tried
on a real board, so this guide uses pasted lines. Nor has a module been reached through a real hub
yet.

## Test the firmware without a board

```sh
pio test -d firmware -e native
```

## To write down

| Check | Result |
|---|---|
| Port name on the Mac | |
| SDA and SCL voltage | |
| Which way round puts button 1 top left | |
| Lines logged for fifty presses | |
| Current with the buttons dark, all white, and at the brightest | |
| Supply reading against a multimeter at 12 V | |
| Two boards exchange messages | |
| Silent at `listen`, including while starting | |
