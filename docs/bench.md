# The bench

A hub, a button pad and the app working together on a desk, with no car. It proves every link before
any of it goes near one. None of this has been done with real hardware yet, so if something else
happens, stop there and note it.

## You need

- A Raspberry Pi 4 with its two CAN boards, and a USB-C cable to the laptop.
- An ESP32 board, version 1.1, with a USB-C cable. A powered USB hub helps if the laptop has few
  ports.
- A NeoTrellis button pad, an 18-way ribbon cable with an adapter, and four short wires.
- Three wires for CAN. Twist the first two together.
- A multimeter.

## 1. The hub

Follow [setting up a hub](hub-setup.md) and answer **bench** when it asks. At the end the app shows its
name at the top left, and "Bench".

## 2. The ESP32 board by itself

Connect only USB. In the app:

1. Choose **Look for USB boards** on the left, then the board.
2. Choose the button pad firmware. If there is none yet, the page gives you the command to build it.
3. Press **Install…** and confirm.

The board's page should then show its version and say that it is online. Its only fault should be
"Buttons not found".

## 3. The buttons

Wire them as [module board](hardware/module-board.md) says, including the check that SDA and SCL are at
3.3 V. The fault should clear. Give button 1 something to do on the board's page, and it should light
up. Press **Save to module** to keep it.

## 4. Join them

Unplug both first.

```text
 ESP32 board                     Hub, on the RS485 CAN HAT
 CAN  H   ─────────────────────  H
 CAN  L   ─────────────────────  L
 CAN  G2  ─────────────────────  a ground pin of the Pi
```

1. Turn the ESP32 board's `120Ω` switch beside its CAN terminal to `ON`.
2. Measure between `H` and `L`. About **60 ohms** is right. At 120, one terminator is missing. The
   hub's may be a jumper or always connected, which [hub hardware](hardware/hub.md) explains.
3. Plug both in again.

## 5. Let them talk

Everything starts out silent, and a CAN message only counts as sent once another device acknowledges
it. So both sides have to be allowed.

1. On the button pad's page, still over USB, choose **Send to our modules** under "What this module may
   send on K-CAN". Save it, or it forgets when it restarts.
2. On the **Car** page, choose the hub, then the same for K-CAN under "What may be sent".

The pad should now appear under **Modules** without "USB" beside it, reached through the hub. You can
unplug its USB cable once it has another supply on `VIN`.

## 6. Press a button

1. Open **Traffic** and choose K-CAN. Right-click its tab to give it a window of its own, beside the
   pad's page.
2. Point button 1 at a steering curve and press it. `0x732` should appear in Traffic.

To give every button something at once, open **Profiles** and choose **New profile…**. Choose a button
in the drawing, then what it does in the list beside it. When the pad is reached, **Put on pad** saves
the whole layout in it. This works over USB and through the hub, and a profile can be made with
nothing plugged in.

To try a button that commands the car, such as DSC off, choose **Command the car** for the pad and for K-CAN. Do
that only on a bench. DSC off first checks that stability control is not busy, so on a bench
something has to be the car: press **Start** on the **Fake car** page. Without it, the button does
nothing, which is right. With it, the page shows what each button does to the car, as far as
[the fake car](fake-car.md) knows.

## When it does not work

| What you see | Look at |
|---|---|
| "Buttons not found" | The four wires, and which end of the adapter is pin 1 |
| A button flashes red | The pad is not allowed to send that, or nothing acknowledges it |
| "CAN bus problem" | `H` and `L` swapped, a missing terminator, no shared ground, or a hub that only listens |
| The pad never appears through the hub | Step 5. Both have to be allowed |
| The Pi restarts again and again | Not enough power from the laptop's port |
