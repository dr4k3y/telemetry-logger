"""Generate installer/app.ico (the program icon) without any image library.

A dark rounded tile with a telemetry trace and a red "recording" dot. Run
after changing the design; the .ico is committed.
"""
import math
import struct
import sys
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
SS = 4  # supersampling per axis

BG = (0x1d, 0x23, 0x2e)
RIM = (0x3a, 0x44, 0x55)
TRACE = (0x4e, 0xa1, 0xff)
DOT = (0xe0, 0x22, 0x22)

# Trace in unit coordinates (x right, y down), like a speed plot over a stage.
TRACE_PTS = [(0.14, 0.78), (0.30, 0.50), (0.40, 0.62), (0.54, 0.36),
             (0.66, 0.56), (0.86, 0.30)]


def seg_dist(px, py, a, b):
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


def sample(x, y, n):
    """Colour (r, g, b, a) at unit position x, y for an icon of n pixels."""
    # Small icons get thicker strokes so they stay readable.
    k = 1.0 if n >= 48 else 1.5
    r = 0.18  # corner radius
    qx, qy = max(abs(x - 0.5) - (0.5 - r), 0.0), max(abs(y - 0.5) - (0.5 - r), 0.0)
    if math.hypot(qx, qy) > r:
        return None
    col = BG
    if math.hypot(qx, qy) > r - 0.035:
        col = RIM
    d = min(seg_dist(x, y, a, b) for a, b in zip(TRACE_PTS, TRACE_PTS[1:]))
    if d < 0.045 * k:
        col = TRACE
    if math.hypot(x - 0.76, y - 0.76) < 0.12 * min(k, 1.25):
        col = DOT
    return col


def render(n):
    rows = []
    for py in range(n):
        row = bytearray()
        for px in range(n):
            acc = [0, 0, 0, 0]
            for sy in range(SS):
                for sx in range(SS):
                    c = sample((px + (sx + 0.5) / SS) / n, (py + (sy + 0.5) / SS) / n, n)
                    if c:
                        for i in range(3):
                            acc[i] += c[i]
                        acc[3] += 1
            a = acc[3]
            if a:
                row += bytes([acc[0] // a, acc[1] // a, acc[2] // a, 255 * a // (SS * SS)])
            else:
                row += b"\0\0\0\0"
        rows.append(bytes(row))
    return rows


def png(n, rows):
    raw = b"".join(b"\0" + r for r in rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def main(out):
    images = [png(n, render(n)) for n in SIZES]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for n, img in zip(SIZES, images):
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(img), offset)
        offset += len(img)
    Path(out).write_bytes(header + entries + b"".join(images))


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "installer/app.ico")
