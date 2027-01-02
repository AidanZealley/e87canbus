# Hub hardware

A Raspberry Pi 4 with two stacked Waveshare boards: a 2-CH CAN HAT+ and an RS485 CAN HAT v2.1. There
are parts for two identical hubs, one for the car and one for the bench. Both boards were tested
together on a Pi with the earlier software in September 2026.

| Bus | Board and channel | SPI | Interrupt | Crystal |
|---|---|---|---|---|
| K-CAN | RS485 CAN HAT | `spi0.0` | GPIO 25 | 12 MHz |
| PT-CAN | HAT+ channel 0 | `spi1.1` | GPIO 22 | 16 MHz |
| F-CAN | HAT+ channel 1 | `spi1.2` | GPIO 13 | 16 MHz |

The HAT+ sits on the Pi and the RS485 CAN HAT on top. Leave the HAT+ in its factory SPI1 setting and
put its logic jumper at 3.3 V.

[hub-setup.md](../hub-setup.md) explains how to install the software. The settings that describe this
wiring are in `crates/hub/pi`: `config.txt` tells the Pi about the boards, and `can.rules`
names each CAN interface by its SPI connection, because Linux numbers them unpredictably.

| Bus | Terminals | Ground | Terminator |
|---|---|---|---|
| K-CAN | `H` and `L` on the RS485 CAN HAT | No terminal. Use a ground pin of the Pi, or `GND` in the row of seven holes on that board | May be fixed. See below |
| PT-CAN, F-CAN | `H` and `L` on the HAT+ | `G` beside them | A switch for each |

## Before connecting it to the car

- **Turn off every 120 ohm terminator.** The car's buses are already terminated. With everything off,
  about 60 ohms between CAN-H and CAN-L is right and about 40 means one too many.
- **Measure the K-CAN one.** Waveshare's
  [schematic](https://files.waveshare.com/upload/1/1d/RS485_CAN_HAT_Schematic.pdf) shows a 120 ohm
  resistor, `R12`, that is always connected. With the Pi off and nothing wired to it, measure between
  that board's `H` and `L`. If it reads about 120 ohms and there is nothing to switch it off, that
  hub must not join the car's K-CAN until `R12` is removed. On a bench it is useful.
- **Power it only through USB-C.** Leave the HAT+ external supply disconnected.
- **Grounds.** The two HAT+ channels share an isolated ground. The RS485 CAN HAT is not isolated, so
  its ground is the Pi's, and the laptop's.
- The CAN chips (SN65HVD230) are
  [designed not to disturb a bus while unpowered](https://ti.com/document-viewer/SN65HVD231/datasheet/feature-description-slos3466913),
  which is why the hub can stay connected while switched off.
