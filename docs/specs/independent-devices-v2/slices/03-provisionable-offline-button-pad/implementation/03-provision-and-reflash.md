# Workstream 3: provision and reflash the pad

Status: software accepted provisionally; H2 and H3 physical gates pending.

## Task packet

### Outcome

`uv run e87ctl provision button-pad --firmware <manifest> --port <serial>` verifies the artifact
and attached board, then performs one confirmed full provisioning operation. A separate
`uv run e87ctl firmware flash button-pad --firmware <manifest> --port <serial>` performs an
ordinary reflash that preserves identity and configuration.

### Scope

- Add the button-pad certificate role to `e87ctl`'s small target and role table. Read the
  installation recovery package through the existing validated path.
- Generate a fresh device UUID, P-256 key and client certificate with the Slice 02 canonical
  `button-pad` role and URI SAN. Create the versioned `e87id` NVS image containing Wi-Fi
  credentials, installation CA, key, certificate and initial TLS clock floor. Do not duplicate
  role or ID outside the certificate. Verify coordinator parser acceptance in an integration test.
- Confirm the serial port, chip and 8 MB flash, revalidate manifest and images, and display the
  microSD removal warning before invoking `esptool`. Show the operation and require explicit
  operator confirmation. Full provisioning writes all images and replaces `e87id` while clearing
  `e87cfg`; ordinary reflash writes neither partition.
- Read the installation recovery package through `--installation` or the existing
  `E87CTL_INSTALLATION` setting. The public provisioning command keeps the specified short form
  when that setting is configured.
- Remove the obsolete AVR button-pad source/upload path and source-only dependencies made useless
  by the replacement if any remain; record the search evidence. Update operator documentation;
  retain coordinator-panel behavior.
- Own H2 bench validation now that the manifest and flash tooling exist. Provide a small, documented
  test fixture that writes valid and invalid `e87cfg` NVS values; keep it outside production
  firmware. Remove microSD before any flash. Check CAN termination with a resistance measurement
  before attaching to a terminated bus, and use an active acknowledging CAN node alongside the
  injector and listen-only pad.

### Non-goals

Wi-Fi joining firmware, TLS firmware, remote update, inventory, certificate rotation, or a
second device target implementation.

### Initial ownership

`e87ctl/src/e87ctl/`, `e87ctl/tests/`, its dependency files, `devices/README.md`, relevant
provisioning docs, and any obsolete AVR material still present. Changes to Workstream 2 manifest
code require an explicit owner handoff recorded in this packet. Do not alter `hosts/` except a
test that verifies coordinator parser acceptance.

### Required seams

Use the accepted Workstream 2 manifest validator and Workstream 1 partition table. Certificate
parsing must match `hosts/src/e87canbus/api/auth.py`. Use the existing recovery package rather
than a new installation store. Preserve the full-provision versus reflash distinction.

### Acceptance criteria

- An artifact built once can be validated and flashed more than once.
- Manifest and attached-board mismatches fail before writing.
- Full provision creates a parser-accepted certificate, replaces identity and clears config.
- Ordinary reflash preserves both `e87id` and `e87cfg`; confirmation clearly names the mode.
- The microSD warning precedes the flash call; declined confirmation writes nothing.
- No obsolete button-pad AVR upload or source-only dependency remains; coordinator-panel still works.
- H2 physically proves offline boot, scene restore/rejection, press feedback, CAN reception and
  no CAN transmission using the reviewed firmware.

### Targeted verification

Run `uv run pytest -q e87ctl/tests` and the focused coordinator authentication integration test
added here, `uv run ruff check e87ctl hosts/tests`, and `uv run mypy`. Use a fake serial/esptool
boundary to prove no-write rejection and exact flash offsets. The lead records H3 physical read-back
evidence separately.

### External validation

- Gate and placement: H2 and H3 after closure, before acceptance.
- Status: Pending.
- Candidate and instructions: use one accepted manifest and the confirmed 8 MB board with microSD
  removed. For H2 use the bench fixture to write valid and invalid `e87cfg` values, power-cycle
  offline, press assigned and unassigned keys, and inject standard 100 kbit/s frames with an
  active acknowledging node. Check termination resistance before bus connection and observe pad
  transmit with a separate interface. For H3 reflash twice, compare identity and configuration
  partitions before and after, then full-provision and compare again; confirm the new certificate
  parses at the coordinator.
- Required evidence: H2 boot, scene, press, received-frame and no-transmit observations; H3
  detected chip and flash size, image offsets, partition read-back or hashes, fresh identity,
  empty config, and operator confirmation result.
- Attempts and lasting decisions: no physical attempt is recorded. Aidan authorized provisional
  software acceptance while H1, H2 and H3 remain required before Slice 03 completion.
- Resume condition: H2 and H3 physical observations pass; otherwise use README gate retry rules.

## Implementation handoff

- Base commit: `a560cd9`.
- Outcome: added confirmed full provision and ordinary reflash commands, fresh certificate and
  versioned NVS identity generation, board checks, a bench-only `e87cfg` writer, and operator docs.
- Files changed: `e87ctl/src/e87ctl/button_pad_flash.py`, `device_certificate.py`,
  `provisioning.py`, `cli.py`, `tests/test_button_pad_flash.py`,
  `scripts/write-button-pad-scene-fixture.py`, a coordinator auth test, dependency files, and
  device READMEs.
- Decisions: Espressif's NVS generator creates `e87id`. Full provision writes an all-FF
  `e87cfg` image in the same esptool operation; ordinary reflash uses only manifest images.
  The `e87id` namespace holds schema version 1, Wi-Fi settings, CA, key, certificate, and initial
  Unix clock floor. Certificate SAN alone carries device role and ID.
- Verification: `uv run pytest -q e87ctl/tests hosts/tests/test_button_pad_provisioning_auth.py`
  passed 147 tests; `uv run ruff check e87ctl hosts/tests`, `uv run mypy`, script mypy with
  `MYPYPATH=e87ctl/src`, and `uv run lint-imports` passed. Fake esptool tests cover board
  rejection, declined confirmation, and exact image offsets. Coordinator auth accepts the
  generated certificate through its proxy-header path.
- Known limitations or external checks: H2 and H3 require the physical board, microSD removal,
  termination measurement, active CAN acknowledging node, and recorded read-back evidence.
- Obsolete source search: `rg --files devices e87ctl | rg -i 'avr|atmega|button.?pad.*upload'`
  and `rg -n 'avrdude|atmega|arduino:avr|button-pad.*upload' devices e87ctl pyproject.toml`
  returned no paths or matches. The coordinator-panel project remains in `devices/`.
- Specification drift: none identified.

## Independent review

- Reviewer: Claude Opus 5.5, medium effort, read-only independent review against `a560cd9`.
- Verdict: provisional software acceptance after one Required fix; H1, H2 and H3 remain physical
  gates.
- Required findings: R1, button-pad copied Slice 02 certificate issuance and skipped the shared
  validator. The copy had already diverged on ten-year validity and CN convention.
- Optional observations: esptool output is hidden during writes; tests could cover more of the
  real NVS and manifest flow; the parser test belonged under `hosts/tests`; the fixture lacked a
  `.py` extension; the bench fixture assumes the correct partition table; chip regex and CLI
  flag handling could be simpler; the handoff needed the base hash.
- Questions: parser test location and whether confirmation should list every offset. The test
  now lives under `hosts/tests`; current confirmation names the mode and persistent partitions.

## Resolution

- Finding dispositions: accepted R1. One shared role-aware issuer and validator now serve
  coordinator, console and button-pad. Issuance validates its own result. Moved the parser test
  to `hosts/tests`, checked exact offsets, added `.py` to the fixture and recorded the base hash.
  Other Optional observations remain nonblocking for provisional software acceptance. Hardware
  read-back and operation logs remain H3 evidence.
- Simplification/deletion pass: removed the duplicate button-pad certificate builder and the old
  Pi-only leaf helpers; the common profile owns one role table and one validity calculation.
- Final verification: 147 focused tests, Ruff, project mypy, fixture mypy, import contracts, and
  `git diff --check` passed after remediation.

## Closure review

- Verdict: Accept for provisional software acceptance. Claude Opus 5.5 medium effort read-only
  closure review confirmed one shared certificate profile preserves Pi behavior and validates
  button-pad issuance. H1, H2 and H3 remain physical gates.
- Remaining required findings: none.
