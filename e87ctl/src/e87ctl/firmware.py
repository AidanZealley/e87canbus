"""Build and validate the button-pad's ordinary flash images."""

from __future__ import annotations

import csv
import hashlib
import json
import shutil
import struct
import subprocess
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Annotated, Literal

from pydantic import AwareDatetime, BaseModel, ConfigDict, Field, StringConstraints, model_validator

from e87ctl.environment import repository_root

FLASH_SIZE = 8 * 1024 * 1024
IMAGE_OFFSETS = {
    "bootloader.bin": 0x1000,
    "partitions.bin": 0x8000,
    "boot_app0.bin": 0xE000,
    "firmware.bin": 0x40000,
}
PARTITIONS = {
    "nvs": (0x9000, 0x5000),
    "otadata": (0xE000, 0x2000),
    "phy_init": (0x10000, 0x1000),
    "e87id": (0x12000, 0x10000),
    "e87cfg": (0x22000, 0x10000),
    "ota_0": (0x40000, 0x3C0000),
    "ota_1": (0x400000, 0x3C0000),
}
PARTITION_TYPES = {
    "nvs": (1, 2), "otadata": (1, 0), "phy_init": (1, 1),
    "e87id": (1, 2), "e87cfg": (1, 2), "ota_0": (0, 0x10), "ota_1": (0, 0x11),
}
MAX_MANIFEST_BYTES = 16 * 1024
Sha256 = Annotated[str, StringConstraints(pattern=r"^[0-9a-f]{64}$")]


class FirmwareArtifactError(Exception):
    """A safe-to-display firmware artifact error."""


class FlashImage(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True, strict=True)

    filename: str
    offset: Annotated[int, Field(ge=0)]
    size_bytes: Annotated[int, Field(gt=0, le=FLASH_SIZE)]
    sha256: Sha256


class FirmwareManifest(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True, strict=True)

    format_version: Literal[1]
    target: Literal["button-pad"]
    chip: Literal["esp32"]
    flash_size_bytes: Literal[8388608]
    build_environment: Literal["button_pad"]
    built_at: AwareDatetime
    git_commit: Annotated[str, StringConstraints(pattern=r"^[0-9a-f]{40}$")]
    git_dirty: bool
    provisioning_interface_version: Literal[1]
    identity_partition_offset: Literal[73728]
    identity_partition_max_size: Literal[65536]
    images: list[FlashImage]

    @model_validator(mode="after")
    def validate_layout(self) -> FirmwareManifest:
        offset = self.built_at.utcoffset()
        if offset is None or offset.total_seconds() != 0:
            raise ValueError("build time must be UTC")
        by_name = {image.filename: image for image in self.images}
        if len(self.images) != len(IMAGE_OFFSETS) or set(by_name) != set(IMAGE_OFFSETS):
            raise ValueError("firmware image set is incomplete or duplicated")
        ordered = sorted(self.images, key=lambda image: image.offset)
        for image in ordered:
            if image.offset != IMAGE_OFFSETS[image.filename]:
                raise ValueError(f"incorrect offset for {image.filename}")
            if image.offset + image.size_bytes > FLASH_SIZE:
                raise ValueError(f"{image.filename} exceeds flash")
        for left, right in zip(ordered, ordered[1:], strict=False):
            if left.offset + left.size_bytes > right.offset:
                raise ValueError("firmware images overlap")
        for image in ordered:
            if image.filename == "firmware.bin":
                if image.size_bytes > PARTITIONS["ota_0"][1]:
                    raise ValueError("application exceeds ota_0")
            elif image.filename == "partitions.bin" and image.size_bytes > 0x1000:
                raise ValueError("partition image exceeds reserved space")
            elif image.filename == "boot_app0.bin" and image.size_bytes > PARTITIONS["otadata"][1]:
                raise ValueError("OTA initializer exceeds otadata")
        return self


def _partition_entries(data: bytes) -> dict[str, tuple[int, int]]:
    entries: dict[str, tuple[int, int]] = {}
    for position in range(0, len(data) - 31, 32):
        magic, kind, subtype, offset, size, label, flags = struct.unpack_from(
            "<HBBII16sI", data, position
        )
        if magic == 0xEBEB:
            if data[position + 16:position + 32] != hashlib.md5(data[:position]).digest():
                raise FirmwareArtifactError("partition image checksum changed")
            if any(byte != 0xFF for byte in data[position + 32:]):
                raise FirmwareArtifactError("partition image has unexpected trailing data")
            break
        if magic != 0x50AA:
            raise FirmwareArtifactError("invalid partition image")
        name = label.partition(b"\0")[0].decode("ascii")
        if name in entries or PARTITION_TYPES.get(name) != (kind, subtype) or flags:
            raise FirmwareArtifactError("invalid partition entry")
        entries[name] = offset, size
    else:
        raise FirmwareArtifactError("partition image has no checksum")
    if entries != PARTITIONS:
        raise FirmwareArtifactError("partition image does not match button-pad layout")
    return entries


def _validate_esp32_image(path: Path) -> None:
    with path.open("rb") as source:
        header = source.read(24)
    if len(header) != 24 or header[0] != 0xE9 or header[3] >> 4 != 3:
        raise FirmwareArtifactError(f"invalid ESP32 8 MB image: {path.name}")
    if int.from_bytes(header[12:14], "little") != 0:
        raise FirmwareArtifactError(f"wrong image chip: {path.name}")


def _digest(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def load_firmware_manifest(path: Path) -> FirmwareManifest:
    """Validate a saved artifact before passing its images to a flash operation."""
    try:
        with path.open("rb") as source:
            document = source.read(MAX_MANIFEST_BYTES + 1)
        if len(document) > MAX_MANIFEST_BYTES:
            raise FirmwareArtifactError("firmware manifest is too large")
        manifest = FirmwareManifest.model_validate_json(document)
        for image in manifest.images:
            image_path = path.parent / image.filename
            if image_path.is_symlink() or not image_path.is_file():
                raise FirmwareArtifactError(f"missing or linked image: {image.filename}")
            if image_path.stat().st_size != image.size_bytes:
                raise FirmwareArtifactError(f"wrong image size: {image.filename}")
            if _digest(image_path) != image.sha256:
                raise FirmwareArtifactError(f"wrong image digest: {image.filename}")
            if image.filename in {"bootloader.bin", "firmware.bin"}:
                _validate_esp32_image(image_path)
        partitions = (path.parent / "partitions.bin").read_bytes()
        _partition_entries(partitions)
        return manifest
    except (OSError, ValueError, UnicodeError) as error:
        raise FirmwareArtifactError(f"invalid firmware artifact: {error}") from error


def _git_details(repository: Path) -> tuple[str, bool]:
    commit = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=repository, text=True
    ).strip()
    dirty = bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=repository))
    return commit, dirty


def _checked_in_partitions(path: Path) -> dict[str, tuple[int, int]]:
    with path.open(newline="") as source:
        rows = csv.reader(line for line in source if not line.lstrip().startswith("#"))
        return {row[0]: (int(row[3], 0), int(row[4], 0)) for row in rows if row}


def build_button_pad(output: Path | None = None) -> Path:
    repository = repository_root()
    project = repository / "devices" / "button-pad"
    if _checked_in_partitions(project / "partitions.csv") != PARTITIONS:
        raise FirmwareArtifactError("checked-in partition table changed")
    subprocess.run(
        [sys.executable, "-m", "platformio", "run", "-d", str(project), "-e", "button_pad"],
        check=True,
    )
    with tempfile.TemporaryDirectory() as temporary:
        metadata_path = Path(temporary) / "metadata.json"
        subprocess.run(
            [sys.executable, "-m", "platformio", "project", "metadata", "-d", str(project),
             "-e", "button_pad", "--json-output-path", str(metadata_path)],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        metadata = json.loads(metadata_path.read_text())["button_pad"]["extra"]
    build_directory = project / ".pio" / "build" / "button_pad"
    sources = {Path(item["path"]).name: (Path(item["path"]), int(item["offset"], 0))
               for item in metadata["flash_images"]}
    sources["firmware.bin"] = (
        build_directory / "firmware.bin", int(metadata["application_offset"], 0)
    )
    if set(sources) != set(IMAGE_OFFSETS):
        raise FirmwareArtifactError("PlatformIO flash image set changed")
    if any(offset != IMAGE_OFFSETS[name] for name, (_, offset) in sources.items()):
        raise FirmwareArtifactError("PlatformIO flash offsets changed")
    if any(name != "boot_app0.bin" and source.parent != build_directory
           for name, (source, _) in sources.items()):
        raise FirmwareArtifactError("PlatformIO image path changed")
    destination = output or Path(tempfile.mkdtemp(
        prefix="button-pad-", dir=_artifact_directory(repository)
    ))
    if output is not None:
        destination.mkdir(parents=True, exist_ok=False)
    images = []
    try:
        for name, (source, offset) in sources.items():
            target = destination / name
            shutil.copyfile(source, target)
            images.append(FlashImage(
                filename=name, offset=offset, size_bytes=target.stat().st_size,
                sha256=_digest(target),
            ))
        commit, dirty = _git_details(repository)
        manifest = FirmwareManifest(
            format_version=1, target="button-pad", chip="esp32", flash_size_bytes=8388608,
            build_environment="button_pad", built_at=datetime.now(UTC).replace(microsecond=0),
            git_commit=commit, git_dirty=dirty, provisioning_interface_version=1,
            identity_partition_offset=0x12000,
            identity_partition_max_size=0x10000, images=images,
        )
        manifest_path = destination / "manifest.json"
        manifest_path.write_text(manifest.model_dump_json(indent=2) + "\n")
        load_firmware_manifest(manifest_path)
        return manifest_path
    except Exception:
        shutil.rmtree(destination)
        raise


def _artifact_directory(repository: Path) -> Path:
    directory = repository / "artifacts" / "firmware"
    directory.mkdir(parents=True, exist_ok=True)
    return directory
