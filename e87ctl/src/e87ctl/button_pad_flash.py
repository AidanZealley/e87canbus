"""Confirmed ESP32 button-pad provisioning and ordinary reflashing."""

from __future__ import annotations

import base64
import csv
import re
import shutil
import subprocess
import sys
import tempfile
import uuid
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path

from cryptography.hazmat.primitives import serialization

from e87ctl.device_certificate import issue_device_certificate
from e87ctl.firmware import PARTITIONS, FirmwareArtifactError, load_firmware_manifest
from e87ctl.recovery import RecoveryPackage, RecoveryPackageError, load_recovery_package


class ButtonPadFlashError(Exception):
    """A safe-to-display flash preparation error."""


def _run(command: list[str]) -> subprocess.CompletedProcess[str]:
    try:
        return subprocess.run(command, check=True, capture_output=True, text=True)
    except (OSError, subprocess.CalledProcessError):
        raise ButtonPadFlashError(
            "board command failed; check the serial port and connection"
        ) from None


def _esptool(port: str, *arguments: str) -> list[str]:
    return [sys.executable, "-m", "esptool", "--chip", "esp32", "--port", port, *arguments]


def check_board(port: str) -> None:
    if not port or port.startswith("-"):
        raise ButtonPadFlashError("a serial port is required")
    result = _run(_esptool(port, "flash-id"))
    output = result.stdout + result.stderr
    chip = re.search(r"^Chip type:\s*(ESP32(?:\s|-[DUP].*)?)$", output, re.MULTILINE)
    size = re.search(r"^Detected flash size:\s*(\S+)", output, re.MULTILINE)
    if chip is None or size is None or size.group(1) != "8MB":
        raise ButtonPadFlashError("attached board must be an ESP32 with 8 MB flash")


def _identity(recovery: RecoveryPackage) -> tuple[str, dict[str, tuple[str, str]]]:
    device_id = str(uuid.uuid4())
    now = datetime.now(UTC).replace(microsecond=0)
    if now >= recovery.authority.certificate.not_valid_after_utc:
        raise ButtonPadFlashError("installation authority has expired")
    key, certificate = issue_device_certificate(
        recovery, role="button-pad", device_id=device_id, common_name=device_id, created_at=now,
    )
    blobs = {
        "ca_pem": recovery.installation_ca_certificate.encode("ascii"),
        "client_key": key.private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        ),
        "client_cert": certificate.public_bytes(serialization.Encoding.PEM),
    }
    entries = {
        "schema_ver": ("u8", "1"),
        "wifi_ssid": ("string", recovery.wifi_ssid),
        "wifi_pass": ("string", recovery.wifi_password.get_secret_value()),
        "clock_floor": ("u64", str(int(now.timestamp()))),
        **{
            name: ("base64", base64.b64encode(value).decode("ascii"))
            for name, value in blobs.items()
        },
    }
    return device_id, entries


def _nvs_image(path: Path, entries: dict[str, tuple[str, str]], size: int) -> None:
    csv_path = path.with_suffix(".csv")
    with csv_path.open("w", newline="") as source:
        writer = csv.writer(source)
        writer.writerow(("key", "type", "encoding", "value"))
        writer.writerow(("e87id", "namespace", "", ""))
        for name, (encoding, value) in entries.items():
            writer.writerow((name, "data", encoding, value))
    try:
        _run([
            sys.executable, "-m", "esp_idf_nvs_partition_gen", "generate",
            str(csv_path), str(path), hex(size), "--version", "2",
        ])
        if path.stat().st_size != size:
            raise ButtonPadFlashError("identity image has an unexpected size")
    finally:
        csv_path.unlink(missing_ok=True)


def flash_button_pad(
    *, manifest_path: Path, port: str, installation_path: Path | None,
    confirm: Callable[[str, str, Path], bool],
) -> str | None:
    """Validate first, then call confirm before any write. Return a new ID for provisioning."""
    try:
        manifest = load_firmware_manifest(manifest_path)
        recovery = load_recovery_package(installation_path) if installation_path else None
    except (FirmwareArtifactError, RecoveryPackageError) as error:
        raise ButtonPadFlashError(str(error)) from None
    check_board(port)
    mode = "FULL PROVISION" if recovery else "ORDINARY REFLASH"
    if not confirm(mode, port, manifest_path):
        raise ButtonPadFlashError("operator declined flash confirmation")
    with tempfile.TemporaryDirectory(prefix="e87-pad-") as temporary:
        staged_manifest = Path(temporary) / manifest_path.name
        try:
            shutil.copyfile(manifest_path, staged_manifest)
            for image in manifest.images:
                shutil.copyfile(manifest_path.parent / image.filename,
                                Path(temporary) / image.filename)
            staged = load_firmware_manifest(staged_manifest)
        except OSError:
            raise ButtonPadFlashError("could not stage firmware artifact") from None
        except FirmwareArtifactError as error:
            raise ButtonPadFlashError(str(error)) from None
        images = [(image.offset, Path(temporary) / image.filename) for image in staged.images]
        device_id = None
        if recovery:
            device_id, entries = _identity(recovery)
            identity_path = Path(temporary) / "e87id.bin"
            _nvs_image(identity_path, entries, PARTITIONS["e87id"][1])
            config_path = Path(temporary) / "e87cfg.bin"
            config_path.write_bytes(b"\xff" * PARTITIONS["e87cfg"][1])
            images.extend(((PARTITIONS["e87id"][0], identity_path),
                           (PARTITIONS["e87cfg"][0], config_path)))
        command = _esptool(port, "write-flash", "--flash-size", "8MB")
        for offset, path in sorted(images):
            command.extend((hex(offset), str(path)))
        _run(command)
        return device_id
