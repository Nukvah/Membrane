"""Builds crates/membrane-app/data/ip-country.bin from the ip-location-db
"user-country" CSV files (PDDL 1.0, public domain).

    python3 -I make_ip_country.py user-country-ipv4-num.csv user-country-ipv6.csv OUT.bin

Format (little endian):
    b"MBIP1"
    u16 n, then n two-letter country codes (2 bytes each)
    u32 n4, n4 x u32 range starts, n4 x u8 country (255 = unknown)
    u32 n6, n6 x u32 range starts (top 32 bits of the IPv6 address), n6 x u8 country
A range runs from its start to the next start. IPv6 is kept at /32 granularity,
which is how registries hand it out; it keeps the file small.
"""
import ipaddress
import struct
import sys


def ranges(path, v6):
    out = []
    for line in open(path, encoding="ascii"):
        a, b, c = line.strip().split(",")
        if v6:
            a = int(ipaddress.IPv6Address(a)) >> 96
            b = int(ipaddress.IPv6Address(b)) >> 96
        else:
            a, b = int(a), int(b)
        out.append((a, b, c.upper()))
    out.sort()
    merged = []  # (start, code), "" for unknown
    end = -1
    for a, b, c in out:
        if b <= end:
            continue  # inside the previous range at this granularity
        a = max(a, end + 1)
        if a > end + 1 and (not merged or merged[-1][1] != ""):
            merged.append((end + 1, ""))
        if not merged or merged[-1][1] != c:
            merged.append((a, c))
        end = b
    if end < 0xFFFFFFFF:
        merged.append((end + 1, ""))
    if merged and merged[0][0] != 0:
        merged.insert(0, (0, ""))
    return merged


def main():
    v4 = ranges(sys.argv[1], False)
    v6 = ranges(sys.argv[2], True)
    codes = sorted({c for _, c in v4 + v6 if c})
    idx = {c: i for i, c in enumerate(codes)}
    assert len(codes) < 255
    out = bytearray(b"MBIP1")
    out += struct.pack("<H", len(codes))
    for c in codes:
        out += c.encode("ascii")
    for table in (v4, v6):
        out += struct.pack("<I", len(table))
        out += struct.pack(f"<{len(table)}I", *(s for s, _ in table))
        out += bytes(idx[c] if c else 255 for _, c in table)
    open(sys.argv[3], "wb").write(out)
    print(f"{len(codes)} countries, {len(v4)} IPv4 and {len(v6)} IPv6 ranges, {len(out)} bytes")


main()
