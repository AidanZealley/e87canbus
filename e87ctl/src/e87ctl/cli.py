from __future__ import annotations

import argparse
import json
import subprocess
import sys
from collections.abc import Sequence
from pathlib import Path

from cryptography.hazmat.primitives import hashes

from e87ctl.button_pad_flash import ButtonPadFlashError, flash_button_pad
from e87ctl.environment import (
    environment_path,
    environment_value,
    load_environment,
    repository_root,
)
from e87ctl.firmware import FirmwareArtifactError, build_button_pad
from e87ctl.macos import SystemDiskutil
from e87ctl.provision import (
    ProvisionCommandError,
    choose_disk,
    choose_image,
    choose_profile,
    confirmation_value,
    describe_disk,
    provision_card,
)
from e87ctl.recovery import (
    InstallationSummary,
    ca_sidecar_path,
    create_recovery_package,
    load_recovery_package,
    write_recovery_package,
)


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="e87ctl")
    commands = parser.add_subparsers(dest="command", required=True)

    image = commands.add_parser("image", help="Manage Raspberry Pi host images")
    image_commands = image.add_subparsers(dest="image_command", required=True)

    build = image_commands.add_parser("build", help="Build a Raspberry Pi host image")
    build.add_argument("role", choices=("coordinator", "console"))

    firmware = commands.add_parser("firmware", help="Manage device firmware")
    firmware_commands = firmware.add_subparsers(dest="firmware_command", required=True)
    firmware_build = firmware_commands.add_parser("build", help="Build device firmware")
    firmware_build.add_argument("target", choices=("button-pad",))
    firmware_build.add_argument("--output", type=Path, metavar="DIRECTORY")
    firmware_flash = firmware_commands.add_parser("flash", help="Reflash a device")
    firmware_flash.add_argument("target", choices=("button-pad",))
    firmware_flash.add_argument("--firmware", type=Path, required=True, metavar="MANIFEST")
    firmware_flash.add_argument("--port", required=True, metavar="SERIAL")

    installation = commands.add_parser("installation", help="Manage an installation")
    installation_commands = installation.add_subparsers(dest="installation_command", required=True)
    create = installation_commands.add_parser(
        "create", help="Create an installation recovery package"
    )
    create.add_argument(
        "--output",
        type=Path,
        metavar="PATH",
        default=environment_path("E87CTL_INSTALLATION"),
        help="Recovery package to write; defaults to $E87CTL_INSTALLATION",
    )
    create.add_argument("--json", action="store_true", help="Print a machine-readable summary")

    provision = commands.add_parser("provision", help="Provision a device or Raspberry Pi SD card")
    provision.add_argument("role", choices=("coordinator", "console", "button-pad"))
    provision.add_argument(
        "--installation",
        type=Path,
        metavar="PATH",
        default=environment_path("E87CTL_INSTALLATION"),
        help="Recovery package to read; defaults to $E87CTL_INSTALLATION",
    )
    provision.add_argument("--image", type=Path, metavar="MANIFEST")
    provision.add_argument("--firmware", type=Path, metavar="MANIFEST")
    provision.add_argument("--port", metavar="SERIAL")
    provision.add_argument("--disk", metavar="DISK")
    provision.add_argument(
        "--profile",
        choices=("car", "bench"),
        default=environment_value("E87CTL_PROFILE"),
        help="Deployment profile; defaults to $E87CTL_PROFILE",
    )
    provision.add_argument("--hostname")
    provision.add_argument(
        "--confirm", metavar="TEXT", help="Supply the exact confirmation text for the disk"
    )
    provision.add_argument("--non-interactive", action="store_true")
    provision.add_argument("--json", action="store_true", help="Print a machine-readable result")

    for name, help_text in (
        ("trust", "Trust an installation CA on this Mac"),
        ("untrust", "Remove an installation CA from this Mac"),
    ):
        command = commands.add_parser(name, help=help_text)
        command.add_argument(
            "--installation",
            type=Path,
            metavar="PATH",
            default=environment_path("E87CTL_INSTALLATION"),
            help="Recovery package; defaults to $E87CTL_INSTALLATION",
        )

    return parser


def _build_image(role: str) -> int:
    script = Path(__file__).resolve().parents[2] / "scripts" / "build-pi-image"
    return subprocess.run([script, role], check=False).returncode


def _create_installation(output: Path | None, json_output: bool) -> int:
    if output is None:
        print("error: --output or E87CTL_INSTALLATION is required", file=sys.stderr)
        return 1

    # Nothing below this boundary may expose an exception carrying generated material.
    try:
        package = create_recovery_package()
        sidecar = write_recovery_package(output, package)
    except Exception:
        print("error: could not create installation", file=sys.stderr)
        return 1

    summary = InstallationSummary(
        installation_id=package.installation_id,
        recovery_package=str(output),
        ca_certificate=str(sidecar),
    )
    if json_output:
        print(json.dumps(summary.model_dump(), separators=(",", ":")))
    else:
        print(f"Created installation {summary.installation_id}")
        print(f"Recovery package: {summary.recovery_package}")
        print(f"Public CA certificate: {summary.ca_certificate}")
    return 0


def _provision(arguments: argparse.Namespace) -> int:
    if arguments.role == "button-pad":
        if arguments.installation is None or arguments.firmware is None or arguments.port is None:
            print(
                "error: button-pad needs --firmware, --port and "
                "--installation or E87CTL_INSTALLATION",
                file=sys.stderr,
            )
            return 1
        return _flash_pad(arguments.firmware, arguments.port, arguments.installation)
    if sys.platform != "darwin":
        print("error: provisioning is supported only on macOS", file=sys.stderr)
        return 1
    if arguments.json and not arguments.non_interactive:
        print("error: --json requires --non-interactive", file=sys.stderr)
        return 1
    if arguments.installation is None:
        print("error: --installation or E87CTL_INSTALLATION is required", file=sys.stderr)
        return 1
    if arguments.non_interactive:
        missing = [
            option
            for option, value in (
                ("--image", arguments.image),
                ("--disk", arguments.disk),
                ("--profile", arguments.profile),
                ("--confirm", arguments.confirm),
            )
            if value is None
        ]
        if missing:
            print(
                f"error: --non-interactive requires {', '.join(missing)}",
                file=sys.stderr,
            )
            return 1

    repository = repository_root()
    diskutil = SystemDiskutil()
    try:
        image = choose_image(
            repository, arguments.role, str(arguments.image) if arguments.image else None
        )
        target = choose_disk(diskutil, arguments.disk)
        profile = choose_profile(arguments.profile)
        confirmation = arguments.confirm
        if confirmation is None:
            print("Destructive action:")
            print(f"  Role: {arguments.role}")
            print(f"  Image manifest: {image}")
            print(f"  Profile: {profile}")
            print(f"  Target: {describe_disk(target)}")
            expected_confirmation = confirmation_value(target)
            confirmation = input(
                f"Type '{expected_confirmation}' to erase and provision this disk: "
            )
        result = provision_card(
            arguments.role,
            installation_path=arguments.installation,
            image_manifest_path=image,
            expected_target=target,
            deployment_profile=profile,
            confirmation=confirmation,
            hostname=arguments.hostname,
            repository=repository,
            diskutil=diskutil,
        )
    except (ProvisionCommandError, EOFError) as error:
        message = (
            str(error)
            if isinstance(error, ProvisionCommandError)
            else "confirmation was not provided"
        )
        print(f"error: {message}", file=sys.stderr)
        return 1

    if arguments.json:
        print(json.dumps(result.model_dump(), separators=(",", ":")))
    else:
        print(f"Prepared {result.role} {result.hostname}")
        serial = result.target_serial or "not reported"
        mounts = ", ".join(result.target_mounts) or "none"
        print(
            f"Target: {result.target_device}: {result.target_model}, "
            f"{result.target_capacity_bytes} bytes, serial {serial}, "
            f"{result.target_protocol}, mounts {mounts}"
        )
        print(f"Device ID: {result.device_id}")
        print(f"Installation ID: {result.installation_id}")
        print(f"Image SHA-256: {result.image_digest}")
        print(f"Application SHA-256: {result.application_digest}")
        print(f"Provisioning SHA-256: {result.provisioning_digest}")
        print("First boot: pending")
    return 0


def _flash_pad(firmware: Path, port: str, installation: Path | None = None) -> int:
    print("Remove the microSD card from the button-pad before connecting or flashing.")

    def confirm(mode: str, serial: str, manifest: Path) -> bool:
        print(f"{mode}: {serial}, firmware {manifest}")
        if mode == "FULL PROVISION":
            print("This replaces e87id with a fresh identity and clears e87cfg.")
        else:
            print("This preserves e87id and e87cfg.")
        try:
            return input(f"Type '{mode}' to continue: ") == mode
        except EOFError:
            return False

    try:
        device_id = flash_button_pad(
            manifest_path=firmware, port=port, installation_path=installation, confirm=confirm,
        )
    except ButtonPadFlashError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    if device_id:
        print(f"Provisioned button-pad {device_id}")
    else:
        print("Reflashed button-pad; identity and configuration were preserved")
    return 0


def _trust(arguments: argparse.Namespace, *, remove: bool) -> int:
    if sys.platform != "darwin":
        print("error: certificate trust management is supported only on macOS", file=sys.stderr)
        return 1
    installation = arguments.installation
    if installation is None:
        print("error: --installation or E87CTL_INSTALLATION is required", file=sys.stderr)
        return 1
    try:
        package = load_recovery_package(installation)
        certificate = ca_sidecar_path(installation)
        if certificate.read_text() != package.installation_ca_certificate:
            raise ValueError("CA sidecar does not match the recovery package")
        fingerprint = package.authority.certificate.fingerprint(hashes.SHA1()).hex().upper()
        command = ["security", "delete-certificate", "-Z", fingerprint]
        if not remove:
            command = [
                "security",
                "add-trusted-cert",
                "-d",
                "-r",
                "trustRoot",
                "-k",
                "/Library/Keychains/System.keychain",
                str(certificate),
            ]
        else:
            command.append("/Library/Keychains/System.keychain")
        subprocess.run(["sudo", *command], check=True)
    except Exception:
        action = "remove" if remove else "trust"
        print(f"error: could not {action} installation CA", file=sys.stderr)
        return 1
    print(f"{'Removed' if remove else 'Trusted'} installation {package.installation_id}")
    print(f"SHA-256: {fingerprint}")
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    load_environment()
    arguments = _parser().parse_args(argv)
    if arguments.command == "image":
        role = getattr(arguments, "role", None)
        if not isinstance(role, str):
            raise AssertionError("image build role was not parsed")
        return _build_image(role)
    if arguments.command == "firmware":
        if arguments.firmware_command == "flash":
            return _flash_pad(arguments.firmware, arguments.port)
        try:
            manifest = build_button_pad(arguments.output)
        except (FirmwareArtifactError, OSError, subprocess.CalledProcessError) as error:
            print(f"error: firmware build failed: {error}", file=sys.stderr)
            return 1
        print(f"Firmware manifest: {manifest}")
        return 0
    if arguments.command == "installation":
        output = getattr(arguments, "output", None)
        json_output = getattr(arguments, "json", None)
        if not isinstance(output, Path | None) or not isinstance(json_output, bool):
            raise AssertionError("installation create arguments were not parsed")
        return _create_installation(output, json_output)
    if arguments.command == "provision":
        return _provision(arguments)
    if arguments.command == "trust":
        return _trust(arguments, remove=False)
    if arguments.command == "untrust":
        return _trust(arguments, remove=True)
    raise AssertionError("command was not parsed")
