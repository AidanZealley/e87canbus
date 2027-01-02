# Module board

Modules use the [WeAct CAN485 ESP32 board](https://github.com/WeActStudio/WeActStudio.CAN485DevBoardV1_ESP32):
ESP32-D0WD-V3, 8 MB flash, isolated CAN and USB serial. PlatformIO calls it `esp32dev` with the flash
size set to 8 MB. Assume no PSRAM.

With the USB socket on the left, as it is printed on version 1.1:

| Where | What | Notes |
|---|---|---|
| Top left | Power, `VIN` and `GND` | 5 to 36 V. Not needed while USB is plugged in |
| Left | USB-C | Power, flashing and the debug log |
| Top right | CAN, `H`, `L` and `G2` | `G2` is the CAN side's own ground, separate from `GND` |
| Above the CAN terminal | `120Ω` switch, `OFF` and `ON` | The CAN terminator |
| Bottom right | RS485, `A/+`, `B/-` and `G1` | Not used. It has a `120Ω` switch of its own, and one marked `PUPD` |
| Bottom middle | Ribbon connector | `1` and `18` are marked at its ends |

USB power passes through a diode on its way in, so power on `VIN` cannot flow back into a laptop.

| Used on the board | Pin |
|---|---|
| CAN receive, transmit | GPIO 26, 27 |
| Supply voltage measurement | GPIO 36 |
| Onboard RGB LED | GPIO 4 |
| Boot button | GPIO 0 |
| microSD | GPIO 13, 14, 15, 2 |
| RS485 | GPIO 17, 21, 22 |

## Ribbon connector

Everything that is free comes out here, on version 1.1 only. Version 1.0 has no ribbon connector, so
it cannot take a button pad without soldering to the chip's own pins. It takes an 18-way flat cable
with 0.5 mm between its contacts, which face the board. At the other end it needs an adapter with
holes for wires.

| Pin | | Pin | | Pin | |
|---|---|---|---|---|---|
| 1 | GND | 7 | GPIO 35 | 13 | GPIO 23 |
| 2 | **3.3 V** | 8 | **GPIO 32** | 14 | GPIO 19 |
| 3 | GPIO 37 | 9 | **GPIO 33** | 15 | GPIO 16 |
| 4 | GPIO 38 | 10 | GPIO 25 | 16 | GPIO 18 |
| 5 | GPIO 39 | 11 | GPIO 12 | 17 | **5 V** |
| 6 | GPIO 34 | 12 | GPIO 5 | 18 | GND |

GPIO 34 and above are inputs only. GPIO 5 and 12 affect start-up.

**An adapter can number its holes backwards.** That depends on which face of the cable its contacts
are on. Both ends are ground, so it looks right until 5 V turns up where 3.3 V should be. Before
wiring anything to an adapter, plug in USB and measure between `GND` on the power terminal and its
holes: 2 should be 3.3 V, and 17 about 5 V, or a little less on USB. If they are swapped, count from
the other end.

## Button pad wiring

The pad is an [Adafruit NeoTrellis](https://learn.adafruit.com/adafruit-neotrellis). Each edge has the
same five contacts, and there is a small white socket on the back. Use either, and go by the names
printed on the board rather than the colours of a cable.

```text
 ESP32 board                            NeoTrellis
 ribbon pin 17   5 V     ─────────────  VIN
 ribbon pin 18   GND     ─────────────  GND
 ribbon pin 8    GPIO 32 ─────────────  SDA
 ribbon pin 9    GPIO 33 ─────────────  SCL
                         not connected  INT
```

Keep the wires short, under about 30 cm. Join ribbon pin 1 to ground too if it is easy, as the lights
can draw more than half an amp and one thin contact carries little.

**Set the pad to 3.3 V first.** The ESP32's pins are damaged by 5 V. On the back of the pad are three
small patches of solder marked `3V`, `Vi2c` and `Vin`, which choose what SDA and SCL rest at:

| Joined | Do this |
|---|---|
| `3V` and `Vi2c` | Nothing. This is right |
| `Vin` and `Vi2c` | Remove that solder and join `3V` and `Vi2c` instead |
| Nothing | Join `3V` and `Vi2c` with a blob of solder |

Then, with nothing else connected:

1. Connect only VIN and GND, and plug in USB.
2. Measure SDA against GND, then SCL. **Both must be about 3.3 V.** At 5 V, stop and look at the
   solder again. Near 0 V, nothing is joined.
3. Unplug USB, connect SDA and SCL, and plug it in again.

Button 1 goes top left. The buttons' numbers are printed beside their lights, under the silicone.

At the brightness allowed now, all white is estimated to draw 480 mA. Measure it before raising that.

## Before connecting one to the car

- **Turn off the terminator** and confirm with a multimeter. The car's bus is already terminated.
- **Add a fuse, and protection from voltage spikes.** The board says 5 to 36 V and has some protection
  of its own. Whether that is enough for a car has not been checked.
- Remove the microSD card before flashing.

## Where this comes from

- WeAct's [schematic](https://github.com/WeActStudio/WeActStudio.CAN485DevBoardV1_ESP32/tree/master/Hardware)
  for version 1.1 and [list of pins](https://github.com/WeActStudio/WeActStudio.CAN485DevBoardV1_ESP32#readme)
- Adafruit's [schematic and board files](https://github.com/adafruit/Adafruit-NeoTrellis-4x4-PCB) for
  the NeoTrellis

None of it has been checked against our own boards yet. If yours differs, believe the board.
