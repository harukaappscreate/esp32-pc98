#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Join the firmware and the disks into one file that is written to address 0x0.

    espflash save-image --chip esp32s3 --merge --skip-padding --flash-size 16mb \\
        --partition-table firmware/esp32s3/partitions.csv FIRMWARE.elf build/firmware.bin
    python3 tools/merge_image.py build/firmware.bin build/pc98_fs.img -o build/esp32-pc98.bin
"""

import argparse
import sys

DISKS_AT = 0x310000  # "pc98" in firmware/esp32s3/partitions.csv


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("firmware", help="merged firmware that begins at 0x0")
    ap.add_argument("disks", help="image made by make_disks.py")
    ap.add_argument("-o", "--output", required=True)
    args = ap.parse_args()
    with open(args.firmware, "rb") as f:
        firmware = f.read()
    with open(args.disks, "rb") as f:
        disks = f.read()
    if len(firmware) > DISKS_AT:
        if firmware[DISKS_AT:].strip(b"\xff"):
            sys.exit(f"{args.firmware} is too large ({len(firmware)} bytes)")
        firmware = firmware[:DISKS_AT]
    with open(args.output, "wb") as f:
        f.write(firmware.ljust(DISKS_AT, b"\xff") + disks)
    print(f"Wrote {args.output}: {DISKS_AT + len(disks)} bytes, for address 0x0")


if __name__ == "__main__":
    main()
