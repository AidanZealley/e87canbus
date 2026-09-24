#!/usr/bin/env python3
"""Write a bench-only scene to e87cfg on a confirmed 8 MB button pad."""

from __future__ import annotations

import argparse
import base64
import csv
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from e87ctl.button_pad_flash import ButtonPadFlashError, check_board
from e87ctl.firmware import PARTITIONS


def scene(case: str) -> bytes:
    buttons = [
        {"assigned": False, "colour": [0, 0, 0], "animation": None}
        for _ in range(16)
    ]
    buttons[0] = {
        "assigned": True,
        "colour": [0, 64, 0],
        "animation": None,
    }
    configuration = {"schema_version": 1, "brightness": 128, "buttons": buttons}
    if case == "invalid":
        configuration["schema_version"] = 2
    document = {"generation": 1, "configuration": configuration}
    return json.dumps(document, separators=(",", ":")).encode()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", required=True)
    parser.add_argument("--case", required=True, choices=("valid", "invalid"))
    args = parser.parse_args()
    print("Remove the microSD card from the button-pad before connecting or flashing.")
    try:
        check_board(args.port)
    except ButtonPadFlashError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    offset, size = PARTITIONS["e87cfg"]
    print(f"Bench fixture: write {args.case} scene to e87cfg at {offset:#x} on {args.port}.")
    if input(f"Type '{args.case.upper()}' to continue: ") != args.case.upper():
        return 1
    with tempfile.TemporaryDirectory(prefix="e87cfg-fixture-") as temporary:
        directory = Path(temporary)
        source = directory / "scene.csv"
        image = directory / "e87cfg.bin"
        with source.open("w", newline="") as output:
            writer = csv.writer(output)
            writer.writerow(("key", "type", "encoding", "value"))
            writer.writerow(("button-pad", "namespace", "", ""))
            encoded = base64.b64encode(scene(args.case)).decode()
            writer.writerow(("envelope", "data", "base64", encoded))
        subprocess.run(
            [sys.executable, "-m", "esp_idf_nvs_partition_gen", "generate",
             str(source), str(image), hex(size), "--version", "2"],
            check=True,
        )
        subprocess.run(
            [sys.executable, "-m", "esptool", "--chip", "esp32", "--port", args.port,
             "write-flash", hex(offset), str(image)],
            check=True,
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
