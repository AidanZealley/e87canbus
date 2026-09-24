# Button pad firmware

The PlatformIO `button_pad` environment targets the WeAct CAN485 ESP32 board with 8 MB internal
flash. `partitions.csv` reserves separate `e87id` and `e87cfg` NVS partitions. The firmware reads
one JSON envelope from namespace `button-pad`, blob key `envelope` in `e87cfg`. An absent or invalid
value leaves all 16 LEDs off in the compiled scene. There is no network startup in this slice.

TWAI receives standard 100 kbit/s frames through RX GPIO26 and TX GPIO27 in listen-only mode. It
drains at most 16 frames per loop and discards their contents.

## Intended NeoTrellis wiring

The custom four-wire JST cable should connect NeoTrellis VIN to the WeAct 5 V header, GND to GND,
SDA to GPIO32 and SCL to GPIO33. GPIO32 and GPIO33 are exposed on the documented V1.1 FPC. They
avoid the board's fixed peripheral and boot strapping pins. This is a wiring choice, not a report
of the assembled cable. Confirm V1.1 FPC access, connector polarity and SDA/SCL pull-up voltage
before connecting the ESP32. Its GPIOs must see 3.3 V logic, not 5 V.

Firmware maps NeoTrellis key numbers 0 to 15 to scene entries 0 to 15. The library numbers keys
in rows from top left to bottom right. Check the installed pad orientation and physical mapping
with a press test.

The firmware caps NeoTrellis brightness at 128/255, Aidan's provisional 50% setting. At full
white, the planning estimate is up to 16 x 30 mA = 480 mA at this setting, plus board overhead.
Neither current nor the supply rating has been measured. Use a current-limited bench supply with
vehicle power and CAN disconnected, measure all 16 LEDs at full white, and lower the ceiling if
needed before vehicle use. The code renders solid, blink and breathe scenes. An assigned key press
turns its LED off for 50 ms, then shows its current colour for 100 ms. Scene brightness scales the
feedback along with the normal scene, beneath the provisional hardware cap. Unassigned keys do
nothing.

The assembled PCB revision, cable continuity and polarity, installed key orientation, supply
setting, full-white current, safe brightness ceiling and final bench wiring remain H1 checks.

## Build and native scene tests

```sh
uv run pio run -d devices/button-pad
uv run pio test -d devices/button-pad -e native
```
