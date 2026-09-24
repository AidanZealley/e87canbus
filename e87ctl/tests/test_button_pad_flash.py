from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest
from e87ctl.button_pad_flash import ButtonPadFlashError, flash_button_pad
from e87ctl.recovery import create_recovery_package

from e87ctl import button_pad_flash


def _artifact(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    manifest = tmp_path / "manifest.json"
    manifest.write_text("test manifest")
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
    pairs = write[write.index("8MB") + 1:]
    assert pairs[::2] == ["0x1000", "0x8000", "0xe000", "0x40000"]
    assert [Path(path).name for path in pairs[1::2]] == [
        "bootloader.bin", "partitions.bin", "boot_app0.bin", "firmware.bin",
    ]
    assert all(Path(path).parent != tmp_path for path in pairs[1::2])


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


def test_flash_uses_validated_copy_if_saved_image_changes_during_preparation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch,
) -> None:
    manifest = _artifact(tmp_path, monkeypatch)
    original = tmp_path / "firmware.bin"
    expected = original.read_bytes()
    validated_path: Path | None = None
    load_manifest = button_pad_flash.load_firmware_manifest

    def validate(path: Path) -> SimpleNamespace:
        nonlocal validated_path
        assert (path.parent / "firmware.bin").read_bytes() == expected
        validated_path = path.parent / "firmware.bin"
        return load_manifest(path)

    monkeypatch.setattr(button_pad_flash, "load_firmware_manifest", validate)
    monkeypatch.setattr(button_pad_flash, "load_recovery_package", lambda path: object())

    def identity(_: object) -> tuple[str, dict[str, tuple[str, str]]]:
        original.write_bytes(b"changed after validation")
        return "device-id", {}

    monkeypatch.setattr(button_pad_flash, "_identity", identity)
    monkeypatch.setattr(
        button_pad_flash, "_nvs_image",
        lambda path, entries, size: path.write_bytes(b"\xff" * size),
    )

    def run(command: list[str]) -> SimpleNamespace:
        if "write-flash" in command:
            paths = [Path(path) for path in command[command.index("8MB") + 2::2]]
            firmware = next(path for path in paths if path.name == "firmware.bin")
            assert firmware == validated_path
            assert firmware.read_bytes() == expected
        return SimpleNamespace(stdout="Chip type: ESP32\nDetected flash size: 8MB\n", stderr="")

    monkeypatch.setattr(button_pad_flash, "_run", run)
    assert flash_button_pad(
        manifest_path=manifest, port="/dev/ttyUSB0", installation_path=tmp_path / "install.json",
        confirm=lambda *_: True,
    ) == "device-id"
    assert original.read_bytes() == b"changed after validation"
