from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest
from e87ctl.button_pad_flash import ButtonPadFlashError, flash_button_pad
from e87ctl.recovery import create_recovery_package

from e87ctl import button_pad_flash


def _artifact(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    manifest = tmp_path / "manifest.json"
    offsets = {
        "bootloader.bin": 0x1000,
        "partitions.bin": 0x8000,
        "boot_app0.bin": 0xE000,
        "firmware.bin": 0x40000,
    }
    for name in offsets:
        (tmp_path / name).write_bytes(name.encode())
    monkeypatch.setattr(
        button_pad_flash, "load_firmware_manifest",
        lambda path: SimpleNamespace(
            images=[
                SimpleNamespace(offset=offset, filename=name)
                for name, offset in offsets.items()
            ]
        ),
    )
    return manifest


def test_reflash_preserves_persistent_partitions_and_requires_confirmation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    manifest = _artifact(tmp_path, monkeypatch)
    commands: list[list[str]] = []

    def run(command: list[str]) -> SimpleNamespace:
        commands.append(command)
        return SimpleNamespace(stdout="Chip type: ESP32\nDetected flash size: 8MB\n", stderr="")

    monkeypatch.setattr(button_pad_flash, "_run", run)
    with pytest.raises(ButtonPadFlashError, match="declined"):
        flash_button_pad(
            manifest_path=manifest, port="/dev/ttyUSB0", installation_path=None,
            confirm=lambda *_: False,
        )
    assert all("write-flash" not in command for command in commands)
    flash_button_pad(
        manifest_path=manifest, port="/dev/ttyUSB0", installation_path=None,
        confirm=lambda *_: True,
    )
    write = commands[-1]
    assert write[write.index("write-flash") + 1:] == [
        "--flash-size", "8MB",
        "0x1000", str(tmp_path / "bootloader.bin"),
        "0x8000", str(tmp_path / "partitions.bin"),
        "0xe000", str(tmp_path / "boot_app0.bin"),
        "0x40000", str(tmp_path / "firmware.bin"),
    ]


def test_wrong_board_stops_before_write(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    manifest = _artifact(tmp_path, monkeypatch)
    commands: list[list[str]] = []

    def run(command: list[str]) -> SimpleNamespace:
        commands.append(command)
        return SimpleNamespace(stdout="Chip type: ESP32\nDetected flash size: 4MB\n", stderr="")

    monkeypatch.setattr(button_pad_flash, "_run", run)
    with pytest.raises(ButtonPadFlashError, match="8 MB"):
        flash_button_pad(
            manifest_path=manifest, port="/dev/ttyUSB0", installation_path=None,
            confirm=lambda *_: True,
        )
    assert all("write-flash" not in command for command in commands)


def test_full_provision_writes_identity_and_clears_config(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    manifest = _artifact(tmp_path, monkeypatch)
    recovery = create_recovery_package()
    monkeypatch.setattr(button_pad_flash, "load_recovery_package", lambda path: recovery)
    monkeypatch.setattr(
        button_pad_flash, "_nvs_image",
        lambda path, entries, size: path.write_bytes(b"\xff" * size),
    )
    commands: list[list[str]] = []

    def run(command: list[str]) -> SimpleNamespace:
        commands.append(command)
        return SimpleNamespace(stdout="Chip type: ESP32\nDetected flash size: 8MB\n", stderr="")

    monkeypatch.setattr(button_pad_flash, "_run", run)
    device_id = flash_button_pad(
        manifest_path=manifest, port="/dev/ttyUSB0", installation_path=tmp_path / "install.json",
        confirm=lambda mode, *_: mode == "FULL PROVISION",
    )
    assert device_id is not None
    write = commands[-1]
    positions = [write[index] for index in range(write.index("8MB") + 1, len(write), 2)]
    assert positions == ["0x1000", "0x8000", "0xe000", "0x12000", "0x22000", "0x40000"]
