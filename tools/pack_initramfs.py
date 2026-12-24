#!/usr/bin/env python3
"""Pack Q4RD (Qet4 InitRD) archive containing user-space ELF binaries."""
import argparse
import struct
import sys

MAGIC = b"Q4RD"
VERSION = 1
HEADER_SIZE = 16
ENTRY_SIZE = 40


def align8(n: int) -> int:
    return (n + 7) & ~7


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", required=True)
    parser.add_argument("entries", nargs="+", help="name=path pairs (first entry must be init)")
    args = parser.parse_args()

    parsed = []
    for item in args.entries:
        if "=" not in item:
            print(f"Invalid entry: {item}", file=sys.stderr)
            return 1
        name, path = item.split("=", 1)
        name_bytes = name.encode("ascii")
        if len(name_bytes) > 32:
            print(f"Entry name too long: {name}", file=sys.stderr)
            return 1
        with open(path, "rb") as f:
            data = f.read()
        parsed.append((name_bytes, data))

    data_offset = align8(HEADER_SIZE + len(parsed) * ENTRY_SIZE)
    cur_offset = data_offset
    table = bytearray()
    payload = bytearray(b"\x00" * (data_offset - HEADER_SIZE - len(parsed) * ENTRY_SIZE))

    for name_bytes, data in parsed:
        name_field = name_bytes.ljust(32, b"\x00")
        table += struct.pack("<32sII", name_field, cur_offset, len(data))
        payload += data
        padded = align8(len(data))
        if padded > len(data):
            payload += b"\x00" * (padded - len(data))
        cur_offset += padded

    total_size = cur_offset
    header = struct.pack("<4sIII", MAGIC, VERSION, len(parsed), total_size)

    with open(args.out, "wb") as out:
        out.write(header)
        out.write(table)
        out.write(payload)

    print(f"   📦 Q4RD packed {len(parsed)} services ({total_size // 1024} KB) -> {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
