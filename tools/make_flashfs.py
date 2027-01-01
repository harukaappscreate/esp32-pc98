#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Build an MBR + FAT16 image for the ESP32-S3 "pc98" internal flash partition.

Default partition layout matches firmware/esp32s3/partitions.csv:
    pc98, data, fat, 0x310000, 0xCF0000   (13,565,952 bytes)

Usage:
    python3 tools/make_flashfs.py -o build/pc98_fs.img games/deeper/build/DEEPER98.IMG
    python3 tools/make_flashfs.py -o build/pc98_fs.img DEEPER98.IMG=games/deeper/build/DEEPER98.IMG FD98.HDM=third_party/freedos98/fd98_2hd.img

Flash onto ESP32-S3 N16R8:
    espflash write-bin 0x310000 build/pc98_fs.img
"""

import argparse
import os
import struct
import sys
import time

SECTOR = 512
PART_START = 32  # 16 KB offset before FAT16 volume
CLUSTER_SECTORS = 4  # 2 KB clusters -> FAT16 for ~13 MB partition
ROOT_ENTRIES = 512
DEFAULT_PART_SIZE = 0xCF0000  # must match firmware/esp32s3/partitions.csv
VOLUME_LABEL = b"PC98       "


def parse_spec(spec):
    """Support either 'path/to/FILE.IMG' or 'SHORT83.EXT=path/to/source'."""
    if "=" in spec:
        short_name, path = spec.split("=", 1)
    else:
        path = spec
        short_name = os.path.basename(spec)
    return short_name, path


def dos_name(name_str):
    base = os.path.basename(name_str).upper()
    if "." in base:
        name, ext = base.rsplit(".", 1)
    else:
        name, ext = base, ""
    ok = set("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-!#$%&'()@^`{}~")
    if not name or len(name) > 8 or len(ext) > 3 or any(c not in ok for c in name + ext):
        sys.exit(f"{name_str}: file name must be 8.3 (letters, digits, _ -); use NAME.EXT=path to rename")
    return name.ljust(8).encode("ascii") + ext.ljust(3).encode("ascii")


def dos_datetime(ts):
    lt = time.localtime(ts)
    d = ((max(lt.tm_year, 1980) - 1980) << 9) | (lt.tm_mon << 5) | lt.tm_mday
    tm = (lt.tm_hour << 11) | (lt.tm_min << 5) | (lt.tm_sec // 2)
    return d, tm


def compute_layout(total_sectors):
    root_sectors = ROOT_ENTRIES * 32 // SECTOR
    fat_sectors = 1
    rsv = 1
    for _ in range(12):
        for cand in range(1, 9):
            data_start = PART_START + cand + 2 * fat_sectors + root_sectors
            if data_start % 8 == 0:  # 4 KB flash-sector aligned
                rsv = cand
                break
        clusters = (total_sectors - rsv - 2 * fat_sectors - root_sectors) // CLUSTER_SECTORS
        need = (clusters + 2) * 2
        fat_new = (need + SECTOR - 1) // SECTOR
        if fat_new == fat_sectors:
            break
        fat_sectors = fat_new
    if not (4085 <= clusters < 65525):
        sys.exit(f"volume out of FAT16 cluster range ({clusters} clusters)")
    return rsv, fat_sectors, root_sectors, clusters


def build_image(specs, part_size, full):
    vol_sectors = part_size // SECTOR - PART_START
    if vol_sectors >= 65536:
        sys.exit("partition exceeds simple 16-bit sector count FAT16 layout")
    rsv, fat_sectors, root_sectors, clusters = compute_layout(vol_sectors)
    cluster_bytes = CLUSTER_SECTORS * SECTOR
    data_start = rsv + 2 * fat_sectors + root_sectors

    fat = [0] * (clusters + 2)
    fat[0] = 0xFFF8
    fat[1] = 0xFFFF

    root = bytearray(root_sectors * SECTOR)
    root[0:11] = VOLUME_LABEL
    root[11] = 0x08  # Volume ID
    entry_idx = 1
    next_cluster = 2
    contents = []
    seen_names = set()

    for spec in specs:
        short_name, path = parse_spec(spec)
        with open(path, "rb") as f:
            data = f.read()
        name83 = dos_name(short_name)
        if name83 in seen_names:
            sys.exit(f"duplicate file name: {short_name}")
        seen_names.add(name83)

        n_clusters = (len(data) + cluster_bytes - 1) // cluster_bytes
        if next_cluster + n_clusters > clusters + 2:
            sys.exit(f"files do not fit in partition ({part_size} bytes)")
        first = next_cluster if n_clusters else 0
        for i in range(n_clusters):
            c = next_cluster + i
            fat[c] = c + 1 if i < n_clusters - 1 else 0xFFFF
        if n_clusters:
            contents.append((first, data))
        next_cluster += n_clusters

        d, tm = dos_datetime(os.path.getmtime(path))
        rec = bytearray(32)
        rec[0:11] = name83
        rec[11] = 0x20  # Archive
        struct.pack_into("<HHHHHHHI", rec, 14, tm, d, d, 0, tm, d, first, len(data))
        root[entry_idx * 32 : entry_idx * 32 + 32] = rec
        entry_idx += 1

        disp_name = name83[:8].decode("ascii").strip()
        disp_ext = name83[8:].decode("ascii").strip()
        shown = f"{disp_name}.{disp_ext}" if disp_ext else disp_name
        print(f"  {shown:12s} {len(data):9d} bytes (cluster {first})", file=sys.stderr)

    used_end = (PART_START + data_start + (next_cluster - 2) * CLUSTER_SECTORS) * SECTOR
    out_size = part_size if full else min(part_size, ((used_end + 4095) // 4096) * 4096)
    img = bytearray(out_size)

    # MBR with one FAT16 partition.
    part = bytearray(16)
    part[4] = 0x04 if vol_sectors < 65536 else 0x06
    struct.pack_into("<II", part, 8, PART_START, vol_sectors)
    img[446:462] = part
    img[510:512] = b"\x55\xAA"

    # FAT16 BPB.
    bpb = bytearray(SECTOR)
    bpb[0:3] = b"\xEB\x3C\x90"
    bpb[3:11] = b"MSWIN4.1"
    struct.pack_into(
        "<HBHBHHBHHHII",
        bpb,
        11,
        SECTOR,
        CLUSTER_SECTORS,
        rsv,
        2,
        ROOT_ENTRIES,
        vol_sectors,
        0xF8,
        fat_sectors,
        32,
        2,
        PART_START,
        0,
    )
    bpb[36] = 0x80
    bpb[38] = 0x29
    struct.pack_into("<I", bpb, 39, int(time.time()) & 0xFFFFFFFF)
    bpb[43:54] = VOLUME_LABEL
    bpb[54:62] = b"FAT16   "
    bpb[510:512] = b"\x55\xAA"

    base = PART_START * SECTOR
    img[base : base + SECTOR] = bpb

    fat_bytes = struct.pack(f"<{len(fat)}H", *fat)
    for copy_i in range(2):
        off = base + (rsv + copy_i * fat_sectors) * SECTOR
        img[off : off + len(fat_bytes)] = fat_bytes

    root_off = base + (rsv + 2 * fat_sectors) * SECTOR
    img[root_off : root_off + len(root)] = root

    for first, data in contents:
        off = base + (data_start + (first - 2) * CLUSTER_SECTORS) * SECTOR
        img[off : off + len(data)] = data

    return img, clusters, next_cluster - 2


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="+", help="Input file(s), optionally SHORT83.EXT=path")
    ap.add_argument("-o", "--output", required=True, help="Output FAT16 partition image path")
    ap.add_argument("--part-size", type=lambda s: int(s, 0), default=DEFAULT_PART_SIZE)
    ap.add_argument("--full", action="store_true", help="Pad output to full partition size")
    args = ap.parse_args()

    out_dir = os.path.dirname(os.path.abspath(args.output))
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)
    img, total_clusters, used_clusters = build_image(args.files, args.part_size, args.full)
    with open(args.output, "wb") as f:
        f.write(img)
    print(
        f"Wrote {args.output}: {len(img)} bytes ({used_clusters}/{total_clusters} clusters used)",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
