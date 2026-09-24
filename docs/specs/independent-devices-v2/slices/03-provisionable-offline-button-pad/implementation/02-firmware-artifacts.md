# Workstream 2: build and verify firmware artifacts

Status: accepted. `WS2-FLASH-LAYOUT-01` is resolved in [plan.md](plan.md).

## Task packet

### Outcome

`uv run e87ctl firmware build button-pad` invokes the checked-in PlatformIO project and emits a
secret-free, self-verifying manifest with every image needed for physical flashing.

### Scope

- Add the button-pad target to `e87ctl`'s small supported-firmware table. Keep it independent of
  the host package.
- Invoke PlatformIO without recreating its build system in Python. Emit bootloader, partition
  table, application and any other required first-flash image with fixed offsets.
- Record manifest format, target, chip, build environment, UTC build time, Git commit and dirty
  flag, provisioning-interface version, identity partition offset and maximum size. For each image
  record filename, offset, byte length and SHA-256.
- Validate all fields, bounded file reads, digest, size, overlap, flash bounds and partition
  consistency before an artifact is accepted. A later flash must be able to revalidate the same
  artifact without a rebuild.

### Non-goals

Board connection, writing flash, certificate issuance, firmware upload to the coordinator, or
generic support for hypothetical firmware targets.

### Initial ownership

`e87ctl/src/e87ctl/`, `e87ctl/tests/`, `e87ctl/pyproject.toml`, relevant lockfile and build
documentation. Touch `devices/button-pad/platformio.ini` only for a documented build integration
fix; the Workstream 1 partition contract is frozen.

### Required seams

Consume Workstream 1's actual PlatformIO images and checked-in partition table. Expose one
validated manifest to Workstream 3. Keep ordinary reflash images separate from identity and
configuration partition data.

### Acceptance criteria

- The specified command builds the project and emits one manifest plus all required flash images.
- A manifest and unchanged images validate on repeated reads; no secrets appear in them.
- Wrong chip, target, flash size, changed digest, length, overlap, offset or out-of-range image
  is rejected before any flash operation can use it.
- The identity offset and capacity agree with the checked-in table. No host-package import appears
  in `e87ctl`.

### Targeted verification

Run `uv run pytest -q e87ctl/tests`, `uv run ruff check e87ctl`, `uv run mypy`, and the new
`uv run e87ctl firmware build button-pad` command. Keep the manifest artifact outside the source
tree or ignored. Tests should cover actual malformed artifact boundaries, not every parser branch.

## Implementation handoff

- Base commit: `627198196d3867714b956605b61f6ac4f907ca4b`
- Outcome: `e87ctl firmware build button-pad` builds with PlatformIO, copies its four flash images
  to an ignored artifact directory, and writes a manifest that can be validated on later reads.
- Files changed: `.gitignore`, `e87ctl/src/e87ctl/cli.py`, `e87ctl/src/e87ctl/firmware.py`,
  `e87ctl/tests/test_firmware.py`, this packet, and `plan.md`.
- Decisions: PlatformIO metadata supplies source paths and offsets. The validator requires the
  accepted fixed offsets, ESP32 8 MB image headers, the checked-in partition layout and checksum,
  image lengths, SHA-256 digests, and nonoverlapping flash ranges. It exposes
  `load_firmware_manifest(path)` for Workstream 3. The default output is a fresh directory under
  ignored `artifacts/firmware/`; `--output` selects a new directory.
- Verification: `uv run pytest -q e87ctl/tests` passed 143 tests. `uv run ruff check e87ctl`
  and `uv run mypy` passed. The real build produced bootloader at `0x1000`, partition
  table at `0x8000`, OTA initializer at `0xe000`, and application at `0x40000`; the saved artifact
  passed `load_firmware_manifest` after the final validation changes.
- Known limitations or external checks: Physical flash behavior remains H3 in Workstream 3.
- Specification drift: None.

## Independent review

- Reviewer: Claude Opus 5.5, medium effort, read-only independent review.
- Verdict: Accept.
- Required findings: None.
- Optional observations: Direct overlap and image-header tests were missing; the build checked
  the generated partition image twice. The CSV parser could report malformed build configuration
  poorly; malformed PlatformIO metadata could also produce a traceback. `--output` is checked
  after the PlatformIO build, and the test fixture repeats partition types. The plan status still
  said Not started. The test and duplicate-check observations informed the single remediation pass;
  the plan status is corrected here. The remaining error-message and fixture suggestions do not affect
  valid artifacts or flash safety, so they are deferred.
- Questions: Workstream 3 should decide how to keep image files stable between final validation
  and `esptool` invocation. The Python module invocation uses the same pinned PlatformIO package
  as `uv run pio` under `uv run e87ctl`.

## Resolution

- Finding dispositions: No Required findings. Added tests that rehash an overlapping bootloader
  and wrong ESP32 image headers. Removed the duplicate generated partition check. Other Optional
  observations remain deferred as described above.
- Simplification/deletion pass: Removed the duplicate partition validation in the build path;
  retained the checked-in CSV check because it verifies the source layout before invoking
  PlatformIO. No obsolete firmware build code or host-package dependency was added.
- Final verification: `uv run pytest -q e87ctl/tests` passed 143 tests; `uv run ruff check e87ctl`,
  `uv run mypy`, and `git diff --check` passed. The real build and saved-artifact read passed.

## Closure review

- Verdict: Accept, from a fresh Claude Opus 5.5 medium read-only closure review.
- Remaining required findings: None. The reviewer verified the new tests reach their intended
  checks and the removed duplicate check leaves saved-artifact validation intact. It ran the
  firmware tests, 13 passed.
