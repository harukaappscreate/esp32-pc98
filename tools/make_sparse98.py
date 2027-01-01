#!/usr/bin/env python3
"""Convert a raw PC-98 HDD image into the lossless sparse S98IMG01 format.

Only non-zero 512-byte sectors are stored, grouped into contiguous runs.
Zero sectors are omitted and reconstructed automatically on read.

Copyright (c) 2026 haruka_apps. MIT License.
"""

from __future__ import annotations

import argparse
import os
import struct
import sys

MAGIC = b"S98IMG01"
SECTOR_SIZE = 512
HEADER_FMT = "<8sIHBBHHIII"
HEADER_SIZE = struct.calcsize(HEADER_FMT)
RUN_FMT = "<III"
RUN_ENTRY_SIZE = struct.calcsize(RUN_FMT)

assert HEADER_SIZE == 32, HEADER_SIZE
assert RUN_ENTRY_SIZE == 12, RUN_ENTRY_SIZE


def make_sparse98(src_path: str, dst_path: str, heads: int, spt: int) -> None:
    size = os.path.getsize(src_path)
    if size == 0 or size % SECTOR_SIZE != 0:
        raise ValueError(f"Input size ({size}) must be a non-empty multiple of {SECTOR_SIZE}")
    if heads <= 0 or heads > 255 or spt <= 0 or spt > 255:
        raise ValueError("heads and spt must be in 1..=255")

    total_sectors = size // SECTOR_SIZE
    cylinders = max(1, min(65535, total_sectors // (heads * spt)))
    zero_sector = b"\x00" * SECTOR_SIZE

    runs: list[tuple[int, int, int]] = []  # (start_lba, count, stored_idx)
    stored_sectors = 0

    # Pass 1: locate contiguous runs of non-zero sectors.
    with open(src_path, "rb") as f:
        run_start: int | None = None
        run_len = 0
        for lba in range(total_sectors):
            sec = f.read(SECTOR_SIZE)
            if sec != zero_sector:
                if run_start is None:
                    run_start = lba
                    run_len = 1
                else:
                    run_len += 1
            else:
                if run_start is not None:
                    runs.append((run_start, run_len, stored_sectors))
                    stored_sectors += run_len
                    run_start = None
                    run_len = 0
        if run_start is not None:
            runs.append((run_start, run_len, stored_sectors))
            stored_sectors += run_len

    data_offset = HEADER_SIZE + len(runs) * RUN_ENTRY_SIZE
    out_dir = os.path.dirname(os.path.abspath(dst_path))
    os.makedirs(out_dir, exist_ok=True)

    # Pass 2: write header, run index, and non-zero sector payloads.
    with open(src_path, "rb") as fin, open(dst_path, "wb") as fout:
        header = struct.pack(
            HEADER_FMT,
            MAGIC,
            total_sectors,
            cylinders,
            heads,
            spt,
            SECTOR_SIZE,
            0,
            len(runs),
            data_offset,
            stored_sectors,
        )
        fout.write(header)
        for start_lba, count, stored_idx in runs:
            payload_offset = data_offset + stored_idx * SECTOR_SIZE
            fout.write(struct.pack(RUN_FMT, start_lba, count, payload_offset))
        for start_lba, count, _stored_idx in runs:
            fin.seek(start_lba * SECTOR_SIZE)
            remaining = count * SECTOR_SIZE
            while remaining > 0:
                chunk = fin.read(min(remaining, 65536))
                if not chunk:
                    raise IOError(f"Unexpected EOF at LBA {start_lba}")
                fout.write(chunk)
                remaining -= len(chunk)

    out_size = os.path.getsize(dst_path)
    ratio = (out_size / size) * 100.0
    print(
        f"Wrote {dst_path}: {out_size:,} bytes ({out_size / (1024 * 1024):.2f} MiB, "
        f"{ratio:.2f}% of {size:,} bytes) | C/H/S={cylinders}/{heads}/{spt} | "
        f"{len(runs)} runs | {stored_sectors} non-zero sectors"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description="Create lossless sparse S98IMG01 PC-98 HDD image")
    parser.add_argument("input", help="Source raw HDD image (.img)")
    parser.add_argument("-o", "--output", required=True, help="Output .S98 file path")
    parser.add_argument("--heads", type=int, default=8, help="CHS heads (default: 8)")
    parser.add_argument("--spt", type=int, default=17, help="CHS sectors per track (default: 17)")
    args = parser.parse_args()
    make_sparse98(args.input, args.output, args.heads, args.spt)
    return 0


if __name__ == "__main__":
    sys.exit(main())
