from __future__ import annotations

import hashlib
import json
import struct
from datetime import UTC, datetime
from pathlib import Path

import pytest
from e87ctl.firmware import (
    FLASH_SIZE,
    IMAGE_OFFSETS,
    PARTITIONS,
    FirmwareArtifactError,
    load_firmware_manifest,
)


def _artifact(directory: Path) -> Path:
    header = bytes.fromhex("e90102300000000000000000000000000000000000000000")
    types = {"nvs": (1, 2), "otadata": (1, 0), "phy_init": (1, 1),
             "e87id": (1, 2), "e87cfg": (1, 2), "ota_0": (0, 0x10), "ota_1": (0, 0x11)}
    partition_data = b"".join(
        struct.pack("<HBBII16sI", 0x50AA, *types[name], offset, size, name.encode(), 0)
        for name, (offset, size) in PARTITIONS.items()
    )
    partition_data += b"\xeb\xeb" + b"\xff" * 14 + hashlib.md5(partition_data).digest()
    content = {
        "bootloader.bin": header,
        "partitions.bin": partition_data,
        "boot_app0.bin": b"\x01" * 8192,
        "firmware.bin": header,
    }
    images = []
    for name, data in content.items():
        (directory / name).write_bytes(data)
        images.append({
            "filename": name,
            "offset": IMAGE_OFFSETS[name],
            "size_bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest(),
        })
    path = directory / "manifest.json"
    path.write_text(json.dumps({
        "format_version": 1,
        "target": "button-pad",
        "chip": "esp32",
        "flash_size_bytes": FLASH_SIZE,
        "build_environment": "button_pad",
        "built_at": datetime.now(UTC).isoformat(),
        "git_commit": "0" * 40,
        "git_dirty": False,
        "provisioning_interface_version": 1,
        "identity_partition_offset": PARTITIONS["e87id"][0],
        "identity_partition_max_size": PARTITIONS["e87id"][1],
        "images": images,
    }))
    return path


def test_saved_artifact_validates_on_repeated_reads(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    assert load_firmware_manifest(path) == load_firmware_manifest(path)


@pytest.mark.parametrize("field,value", [
    ("target", "other"),
    ("chip", "esp32s3"),
    ("flash_size_bytes", 4 * 1024 * 1024),
    ("identity_partition_offset", 0x22000),
])
def test_wrong_contract_is_rejected(tmp_path: Path, field: str, value: str | int) -> None:
    path = _artifact(tmp_path)
    document = json.loads(path.read_text())
    document[field] = value
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError):
        load_firmware_manifest(path)


def test_changed_image_is_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    with (tmp_path / "firmware.bin").open("ab") as target:
        target.write(b"changed")
    with pytest.raises(FirmwareArtifactError, match="wrong image size"):
        load_firmware_manifest(path)


def test_same_size_image_change_is_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    (tmp_path / "boot_app0.bin").write_bytes(b"\x02" * 8192)
    with pytest.raises(FirmwareArtifactError, match="wrong image digest"):
        load_firmware_manifest(path)


def test_wrong_offset_is_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    document = json.loads(path.read_text())
    document["images"][3]["offset"] = 0xE000
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError):
        load_firmware_manifest(path)


def test_overlapping_images_are_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    bootloader = tmp_path / "bootloader.bin"
    data = bootloader.read_bytes().ljust(0x7001, b"\xff")
    bootloader.write_bytes(data)
    document = json.loads(path.read_text())
    document["images"][0]["size_bytes"] = len(data)
    document["images"][0]["sha256"] = hashlib.sha256(data).hexdigest()
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError, match="overlap"):
        load_firmware_manifest(path)


@pytest.mark.parametrize("index,value", [(3, 0x20), (12, 1)])
def test_rehashed_wrong_image_header_is_rejected(tmp_path: Path, index: int, value: int) -> None:
    path = _artifact(tmp_path)
    firmware = tmp_path / "firmware.bin"
    data = bytearray(firmware.read_bytes())
    data[index] = value
    firmware.write_bytes(data)
    document = json.loads(path.read_text())
    document["images"][3]["sha256"] = hashlib.sha256(data).hexdigest()
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError, match="image"):
        load_firmware_manifest(path)


def test_application_outside_partition_is_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    document = json.loads(path.read_text())
    document["images"][3]["size_bytes"] = PARTITIONS["ota_0"][1] + 1
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError):
        load_firmware_manifest(path)


def test_rehashed_partition_layout_is_rejected(tmp_path: Path) -> None:
    path = _artifact(tmp_path)
    partition_path = tmp_path / "partitions.bin"
    data = bytearray(partition_path.read_bytes())
    index = list(PARTITIONS).index("e87id")
    struct.pack_into("<I", data, index * 32 + 4, 0x13000)
    partition_path.write_bytes(data)
    document = json.loads(path.read_text())
    document["images"][1]["sha256"] = hashlib.sha256(data).hexdigest()
    path.write_text(json.dumps(document))
    with pytest.raises(FirmwareArtifactError, match="partition image"):
        load_firmware_manifest(path)
