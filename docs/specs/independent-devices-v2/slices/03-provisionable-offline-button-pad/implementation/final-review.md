# Provisionable offline button pad whole-feature review

Status: Whole-feature software review accepted provisionally. H1, H2 and H3 still require
physical evidence before Slice 03 acceptance.

## Reviewer task packet

Review the full integration branch against the starting commit in `plan.md` and the approved
Slice 03 sources. Read accepted handoffs, but independently inspect the combined diff and nearby
code. Audit specification completeness, partition and manifest consistency, scene validation,
boot ordering, receive-only CAN, certificate identity, flash safety, obsolete AVR removal,
dependency direction, tests and documentation. Confirm physical evidence is recorded without
claiming a software test proves it. Run `uv run pytest -q`, `uv run mypy`,
`uv run ruff check e87ctl hosts scripts/watch_frontend_contracts.py`, and the firmware build
command when available. Report Required, Optional and Question findings with evidence and owner.

## Initial whole-feature review

- Reviewer: Codex, independent whole-feature review, 2026-09-24.
- Branch, base, and reviewed head: `feature/provisionable-offline-button-pad`,
  `627198196d3867714b956605b61f6ac4f907ca4b`, `6476264`.
- Verification run: `uv run mypy`, `uv run ruff check e87ctl hosts
  scripts/watch_frontend_contracts.py`, `uv run pio run -d devices/button-pad`,
  `uv run pio test -d devices/button-pad -e native`, and `git diff --check` passed.
  `uv run pytest -q` stopped at collection because the existing root dev dependencies install
  `httpx2`, while FastAPI's test client imports `httpx`. With that missing test dependency supplied
  for this invocation, `uv run --with httpx pytest -q` passed 662 tests. The focused
  `uv run pytest -q e87ctl/tests hosts/tests/test_button_pad_provisioning_auth.py` passed 147.
- Acceptance-criteria audit: The combined diff contains the 8 MB partition layout, complete scene
  parser, safe local boot path, bounded listen-only CAN receive path, four-image manifest, distinct
  provision and reflash modes, shared certificate profile and coordinator parser test. No obsolete
  AVR source or upload path appeared in the changed tree. Software tests and static inspection do
  not establish H1 wiring and current limits, H2 bench behavior or H3 flash/read-back behavior.
- Required findings by owner: **R1, Workstream 3.** `button_pad_flash.py` revalidates the saved
  artifact at lines 113-117, then passes paths to those same mutable image files to `esptool` at
  lines 118-135. Full provisioning generates its identity image between validation and the flash
  call. Another process can alter an image during that interval, so bytes with a changed digest can
  reach `esptool` after validation. Copy the validated images to a private temporary directory,
  validate those copies, and pass only the copies to `esptool`. A focused test should change an
  original image after preparation and show that the command still uses validated bytes.
- Optional observations: The root `pytest` command needs its pre-existing `httpx` dependency
  corrected separately. The flash command hides `esptool` output, which makes H3 operation logs
  less useful; partition read-back remains the required evidence.
- Questions: H2's plan calls for proof that standard frames were received, while the firmware
  deliberately discards frames without a trace or counter. The H2 owner should record a concrete
  observation method, such as a debugger observation of successful `twai_receive`, before calling
  that gate complete.
- Verdict: Changes requested for R1. Software acceptance remains provisional; H1, H2 and H3 are
  pending physical gates.

## Lead triage

- Accepted findings and owners: R1 assigned to a fresh implementation agent with ownership of
  `e87ctl/src/e87ctl/button_pad_flash.py` and `e87ctl/tests/test_button_pad_flash.py`.
- Rejected findings and reasons: None.
- Deferred optional observations: Root `httpx` test dependency and hidden `esptool` output do not
  affect this correction. H3 still requires physical read-back evidence.
- Drift requiring user decision: None. The staged-copy fix preserves the approved flash contract.

## Focused closure

- Reviewed head: `6476264` plus the uncommitted R1 correction.
- Finding outcomes: R1 closed. The flash command copies the manifest and four images into a private
  temporary directory after confirmation, validates that staged artifact, and passes those staged
  paths to `esptool` in both modes. A test changes the original application image during full
  provision preparation and confirms the command still uses the validated staged bytes.
- Final simplification assessment: The old second validation of mutable originals was removed;
  staging and one validation now cover both flash modes without another flash path.
- Remaining blockers: No software finding remains. H1, H2 and H3 are pending physical gates.
- Verdict: Accept for provisional software closure. A fresh Claude Opus 5.5 medium read-only
  session reviewed R1 and its test, found no release-blocking defect, and accepted the correction.

## Completion record

- Final verification: The implementation agent passed all four focused flash tests, Ruff, mypy
  and `git diff --check` after correction. The earlier combined-branch run passed 662 tests with
  `httpx` supplied for the command, firmware build, three native scene tests, Ruff and mypy.
- External validation pending: H1 assembled wiring, physical key map and current limit; H2 local
  boot, scene, press and CAN behavior; H3 provision and reflash read-back on the confirmed board.
- Specification drift: None.
