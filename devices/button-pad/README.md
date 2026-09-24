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

## Provision and reflash

Build once with `uv run e87ctl firmware build button-pad`. Keep the emitted `manifest.json` and
four images together. Set `E87CTL_INSTALLATION` to the validated installation recovery package,
or pass `--installation` when provisioning. On the confirmed 8 MB ESP32 board, with its microSD
removed, run:

```sh
uv run e87ctl provision button-pad --firmware artifacts/firmware/NAME/manifest.json --port /dev/ttyUSB0
uv run e87ctl firmware flash button-pad --firmware artifacts/firmware/NAME/manifest.json --port /dev/ttyUSB0
```

Each command probes the chip and flash size, checks the saved artifact, displays its mode, and
requires the mode text as confirmation. Full provision issues a new P-256 client certificate and
writes `e87id` while clearing `e87cfg`. Ordinary reflash writes only the four firmware images.
`e87id` NVS namespace `e87id` has `schema_ver` (u8, value 1), `wifi_ssid`, `wifi_pass`,
`ca_pem`, `client_key`, `client_cert` and `clock_floor` (Unix seconds, u64). The certificate URI
SAN contains the installation ID, `button-pad` role and device UUID. No separate role or ID key
is stored.

## H2 bench fixture

The fixture lives outside production firmware. It writes one complete scene or a rejected scene
to `e87cfg` at `0x22000` without touching `e87id`:

```sh
uv run python e87ctl/scripts/write-button-pad-scene-fixture.py --port /dev/ttyUSB0 --case valid
uv run python e87ctl/scripts/write-button-pad-scene-fixture.py --port /dev/ttyUSB0 --case invalid
```

Power-cycle offline after each write. The valid case assigns key 0 solid green and leaves the
other keys unassigned. The invalid case changes `schema_version` to 2, so every LED should stay
off. Press key 0 and an unassigned key in the valid case to check feedback. Remove microSD before
each flash. Measure CAN termination resistance before connecting to a terminated bus. Inject
standard 100 kbit/s frames with an active acknowledging CAN node alongside the injector and the
listen-only pad. Use a separate interface to observe that the pad transmits no frames. Record
boot, scene, press, received-frame and no-transmit observations before closing H2.
