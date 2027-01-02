# Module board

Modules use the [WeAct CAN485 ESP32 board](https://github.com/WeActStudio/WeActStudio.CAN485DevBoardV1_ESP32):
ESP32-D0WD-V3, 8 MB flash, isolated CAN and USB serial. PlatformIO calls it `esp32dev` with the flash
size set to 8 MB. Assume no PSRAM.

| Function | Pin |
|---|---|
| CAN receive, transmit | GPIO 26, 27 |
| Supply voltage measurement | GPIO 36 |
| Onboard RGB LED | GPIO 4 |
| Boot button | GPIO 0 |
| microSD | GPIO 13, 14, 15, 2 |
| RS485 | GPIO 17, 21, 22 |

Version 1.1 adds a ribbon connector with GPIO 5, 12, 16, 18, 19, 23, 25, 32 to 35 and 37 to 39.
GPIO 34 and above are inputs only. GPIO 5 and 12 affect start-up.

## Button pad wiring

NeoTrellis power to 5 V, ground to ground, SDA to GPIO 32 and SCL to GPIO 33. Check that the
NeoTrellis pulls SDA and SCL to 3.3 V, not 5 V, before connecting them. At half brightness, all white
is estimated at 480 mA. Measure it.

## Before connecting one to the car

- **Turn off the terminator** and confirm with a multimeter. The car's bus is already terminated.
- **The supply range is not confirmed for a car.** Check the board's regulator and add a fuse and
  transient protection first.
- **Use USB or 12 V, not both,** until the schematic confirms they can be connected together.
- Remove the microSD card before flashing.
