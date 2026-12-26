"""Names the functions behind the addresses of an error report: python tools/where.py EXE 1A2B 3C4D

EXE is the same commit built with symbols, its code is byte for byte the same as in the stripped one:
CARGO_TARGET_DIR=target/symbols cargo rustc --release -- -C strip=none
"""
import bisect
import struct
import sys

data = open(sys.argv[1], "rb").read()
pe = struct.unpack_from("<I", data, 0x3C)[0]
count, _, table, symbols, optional = struct.unpack_from("<HIIIH", data, pe + 6)
starts = [struct.unpack_from("<I", data, pe + 24 + optional + 40 * i + 12)[0] for i in range(count)]
names = table + symbols * 18
if not table:
    sys.exit("this exe has no symbols")

found, i = [], 0
while i < symbols:
    raw, value, section, kind, _, extra = struct.unpack_from("<8sIhHBB", data, table + i * 18)
    if section == 1 and kind == 0x20:
        if raw[:4] == b"\0" * 4:
            at = names + struct.unpack("<I", raw[4:])[0]
            raw = data[at : data.index(b"\0", at)]
        found.append((starts[0] + value, raw.rstrip(b"\0").decode()))
    i += 1 + extra
found.sort()

for address in sys.argv[2:]:
    a = int(address.split("+")[-1], 16)
    start, name = found[max(bisect.bisect_right(found, (a, "\x7f")) - 1, 0)]
    print(f"{a:X}  {name}  +{a - start:X}")
