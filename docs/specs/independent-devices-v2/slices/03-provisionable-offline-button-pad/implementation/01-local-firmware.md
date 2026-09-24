# Workstream 1: local firmware and CAN reception

Status: Accepted as a provisional software candidate; H1 physical verification remains pending.

## Task packet

### Outcome

An ESP32 button pad renders a safe local scene, scans the physical keys, and receives K-CAN frames
in listen-only mode without Wi-Fi or coordinator access.

### Scope

- Create `devices/button-pad/` with PlatformIO ESP32 Dev Module, explicit 8 MB flash and the
  checked-in partition table from the board reference.
- Implement the small ESP32 renderer and strict whole-envelope validation against the Slice 02
  scene. Restore one `e87cfg` NVS value atomically or use a compiled safe scene. Leave an invalid
  stored value unable to change any active scene entry.
- Scan NeoTrellis using measured I2C pins and physical order. Assigned presses flash locally at
  the safe brightness ceiling; unassigned presses do nothing. Do not implement remote delivery.
- Configure TWAI GPIO26/27 at 100 kbit/s, listen-only. Bound frame draining, accept valid standard
  frames and discard payloads. Do not decode, trace, transmit or change LEDs from CAN contents.
- Record assembled PCB revision, pins, logical mapping, measured brightness ceiling and bench
  wiring in the device README. Add a native PlatformIO test environment for scene validation.
- Pin PlatformIO as an `e87ctl` dependency and update both lockfiles so `uv run pio` works in a
  fresh checkout. Workstream 2's build command uses this same executable.

### Non-goals

Wi-Fi, TLS, HTTP, SSE, coordinator feedback, BMW signal decoding, SD use, OTA and a shared
firmware framework. The identity partition is reserved here; provisioning owns its contents.

### Initial ownership

`devices/button-pad/**`, `e87ctl/pyproject.toml`, root `uv.lock` and `e87ctl/uv.lock` for
PlatformIO. The coordinator-panel project stays separate. Any obsolete AVR material identified
here is handed to Workstream 3 for removal, not preserved as an adapter.

### Required seams

The `e87cfg` partition and envelope format follow the first-delivery document; no guessed
alternate schema. Workstream 2 consumes this PlatformIO project and partition table. Workstream 3
uses the partition names and offsets for safe flashing.

### Acceptance criteria

- PlatformIO builds for the selected ESP32 with explicit 8 MB layout.
- Boot does not wait for network state; compiled scene is safe on absent or invalid `e87cfg`.
- Native scene tests prove complete valid input applies and invalid input leaves the prior scene
  intact. Workstream 3 owns physical power-cycle, press and CAN proof at H2.
- The compiled scene and renderer use the H1 measured current limit; the firmware contains no
  guessed LED ceiling.
- README records measured hardware facts, revision and bench wiring.

### Targeted verification

Run `uv run pio run -d devices/button-pad` and
`uv run pio test -d devices/button-pad -e native`. The lead records the build and native test
results. Physical behavior remains pending at H2 in Workstream 3.

### External validation

- Gate and placement: H1 before Slice 03 completion; candidate pin choice and provisional software
  acceptance were authorized before measurements.
- Status: Pending before Slice 03 completion. Aidan authorized provisional software acceptance and
  a custom cable to chosen GPIOs; assembled-board measurements are still required.
- Candidate and instructions: inspect the assembled board and NeoTrellis wiring, confirm exposed
  I2C pins and each key position. Remove the microSD card before flashing a minimal LED test.
  Use a current-limited bench supply and initially low brightness. Measure full-white current
  across all 16 LEDs, increasing only within
  the supply and board limits, and choose a ceiling at or below the measured safe value. Keep
  vehicle power and CAN disconnected during this measurement.
- Required evidence: PCB revision, pin and key map, supply setting, measured full-white current,
  chosen safe brightness and bench wiring.
- Attempts and lasting decisions: H1 measurements were not available on 2026-09-24. No NeoTrellis
  pins, key order or LED current ceiling were guessed. The PlatformIO project, scene parser, NVS
  restore and fixed-board TWAI path were built independently of H1. Aidan confirmed the four-wire
  JST connection, with NeoTrellis VIN supplied by the WeAct board's 5 V header. The 50% LED
  brightness and estimated 480 mA for 16 full-white LEDs are planning values, not a measured safe
  ceiling. The physical key order, assembled PCB revision, bench supply rating, wiring polarity and
  current measurement remain unknown. Aidan later authorized choosing the I2C pins for his custom
  cable. Firmware now uses SDA GPIO32 and SCL GPIO33 on the documented V1.1 FPC, with a provisional
  128/255 LED brightness ceiling. The library's row-major key numbering is the candidate mapping.
- Resume condition: confirm the assembled revision, cable and key mapping, and measured current
  before closing H1 and connecting vehicle power.

## Implementation handoff

- Base commit: `627198196d3867714b956605b61f6ac4f907ca4b`
- Outcome: Added the firmware project, strict whole-envelope scene validation, safe all-off default,
  `e87cfg` NVS restore, bounded listen-only CAN reception, NeoTrellis key scanning and local
  rendering on the intended GPIO32/33 cable. Physical H1 verification remains open.
- Files changed: `devices/button-pad/**`, `e87ctl/pyproject.toml`, root `uv.lock`, `e87ctl/uv.lock`.
- Decisions: `e87cfg` uses NVS namespace `button-pad` and blob key `envelope`; its value is the
  complete JSON envelope, limited to 4096 bytes. PlatformIO 6.1.18, ArduinoJson 7.4.2 and Adafruit
  seesaw 1.7.9 are pinned. The 50% brightness ceiling is provisional, not measured.
- Verification: `uv run pio run -d devices/button-pad` passed. Bootloader and application image
  headers declare 8 MB flash. `uv run pio test -d devices/button-pad -e native` passed 3 tests.
  Both commands passed again after NeoTrellis integration and the custom-cable pin choice.
- Known limitations or external checks: H1 still needs the assembled PCB revision, cable and key
  mapping, bench wiring, full-white current and safe brightness ceiling. H2 physical behavior is
  pending.
- Specification drift: None. Workstream 1 acceptance remains open pending H1.

## Independent review

- Reviewer: Claude Opus 5.5, medium effort, read-only plan mode, 2026-09-24.
- Verdict: Changes requested. H1 still blocks acceptance independently of code review.
- Required findings: R1, the white press flash in `src/main.cpp` ignores scene brightness and
  button colour, contrary to the first-delivery contract. Accepted for correction.
- Optional observations: Floating PlatformIO platform versions, timer rollover, 4 KB stack
  buffer, limited native animation coverage, no NeoTrellis retry, and USB power budget. The
  timer correction joins R1 because its elapsed-time design fixes both. The others do not block
  this packet; the bench supply check covers the power concern.
- Questions: A solid button needs a visible flash even when already lit. Use a short off/on blink
  in its current colour, scaled by scene brightness. Check NeoTrellis SDA/SCL pull-up voltage
  at H1 before applying power. PlatformIO remains a runtime dependency as the packet specifies.

## Resolution

- Finding dispositions: R1 corrected with a 50 ms off phase followed by 100 ms at the assigned
  colour. Both phases respect scene brightness and the provisional physical cap. The elapsed-time
  timer also resolves O2. O1 and O3 through O6 remain optional; Q2 is now in the H1 cable check.
- Simplification/deletion pass: Reused one colour-scaling path for normal rendering and press
  feedback; no feedback-only brightness or extra scene state remains.
- Final verification: ESP32 PlatformIO build and all 3 native scene tests passed after correction.

## Closure review

- Verdict: Claude Opus 5.5, medium effort, fresh read-only session: R1 closed; no remaining
  Required code findings in the correction.
- Remaining required findings: None in code. H1 remains an external acceptance gate.

## Provisional software acceptance

- Decision: Aidan authorized accepting the reviewed Workstream 1 software candidate on
  2026-09-24 so sequential software work can continue. The ESP32 build, three native scene tests
  and focused closure review are sufficient for this limited acceptance.
- Physical limits: GPIO32/33 and the 128/255 LED ceiling remain provisional. H1 requires the
  assembled revision, cable continuity and polarity, 3.3 V I2C pull-up check, physical key map,
  bench wiring, full-white current and measured safe ceiling. H2 and H3 also remain pending.
- Slice 03 cannot be called complete until those physical gates pass and the README records
  measured facts. Any hardware-driven firmware correction must receive targeted verification and
  review if it changes accepted behavior or contracts.

## Flash layout correction after Workstream 2 escalation

- Workstream 2 found that PlatformIO places an 8 KiB OTA initialization image at `0xe000`, across
  the original `nvs` and `otadata` boundary. Its metadata also used `0x10000` for the application
  while `ota_0` begins at `0x40000`.
- `nvs` now ends at `0xe000`, `otadata` spans `0xe000` to `0x10000`, and `phy_init` occupies
  `0x10000` to `0x11000`. The `e87id` and `e87cfg` offsets and sizes are unchanged. PlatformIO's
  application upload offset is explicitly `0x40000`.
- Verification after correction: ESP32 build and all three native tests passed. PlatformIO metadata
  reports images at `0x1000` (17,536 bytes), `0x8000` (3,072 bytes) and `0xe000` (8,192 bytes),
  with application offset `0x40000`. The built application is 311,504 bytes, within `ota_0`.
  Decoding the generated partition image confirms every offset and size in the corrected table.
  No image overlaps `e87id` or `e87cfg`.
- Review: The corrected bounds keep the partition image before `nvs`, the OTA initialization image
  exactly inside `otadata`, and the application within `ota_0`. This resolves
  `WS2-FLASH-LAYOUT-01` for Workstream 2's artifact implementation. Hardware flashing remains H3.
- Independent review: Claude Opus 5.5, medium effort, read-only plan mode, 2026-09-24. Verdict:
  Accept. No Required findings. It confirmed generated image boundaries, 8 MB image headers,
  partition alignment, `ota_0` boot selection and unchanged persistent partitions. The stale
  Workstream 2 blocked status was an Optional finding and is corrected in the plan and its packet.
- Decision: Reaccept the corrected Workstream 1 software boundary. H1 and H3 still require
  physical evidence; neither blocks Workstream 2's artifact implementation.
