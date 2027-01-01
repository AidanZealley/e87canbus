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
put its logic jumper at 3.3 V. In `/boot/firmware/config.txt`:

```ini
dtparam=spi=on
dtoverlay=spi1-3cs
dtoverlay=mcp2515-can0,oscillator=12000000,interrupt=25,spimaxfrequency=2000000
dtoverlay=mcp2515,spi1-1,oscillator=16000000,interrupt=22,speed=10000000
dtoverlay=mcp2515,spi1-2,oscillator=16000000,interrupt=13,speed=10000000
```

Linux numbers CAN interfaces unpredictably, so udev names them by SPI connection:

```text
SUBSYSTEM=="net", ACTION=="add", KERNEL=="can*", KERNELS=="spi0.0", NAME="kcan"
SUBSYSTEM=="net", ACTION=="add", KERNEL=="can*", KERNELS=="spi1.1", NAME="ptcan"
SUBSYSTEM=="net", ACTION=="add", KERNEL=="can*", KERNELS=="spi1.2", NAME="fcan"
```

## Before connecting it to the car

- **Turn off every 120 ohm terminator.** The car's buses are already terminated. With everything off,
  about 60 ohms between CAN-H and CAN-L is right and about 40 means one too many.
- **Power it only through USB-C.** Leave the HAT+ external supply disconnected.
- **Grounds.** The two HAT+ channels share an isolated ground. The RS485 CAN HAT is not isolated, so
  its ground is the Pi's, and the laptop's.
- The CAN chips (SN65HVD230) are
  [designed not to disturb a bus while unpowered](https://ti.com/document-viewer/SN65HVD231/datasheet/feature-description-slos3466913),
  which is why the hub can stay connected while switched off.
