#!/usr/bin/env python3
"""Gate 0: does CPU Rio paint terminal images? Stdlib only, no chafa needed.

Usage: python3 rio-image-test.py kitty|sixel|iterm2
Draws a 240x120 test card: red/green/blue/yellow quadrants + white diagonal.
If you see the card, that protocol paints in this Rio build/renderer.
"""
import base64, struct, sys, zlib

W, H = 240, 120
RED, GREEN, BLUE, YELLOW, WHITE = (230, 40, 40), (40, 200, 90), (50, 90, 230), (240, 200, 40), (255, 255, 255)

def pixel(x, y):
    if abs(x - 2 * y) < 4:            # white diagonal
        return WHITE
    if y < H // 2:
        return RED if x < W // 2 else GREEN
    return BLUE if x < W // 2 else YELLOW

def rgb_bytes():
    return bytes(c for y in range(H) for x in range(W) for c in pixel(x, y))

def png_bytes():
    raw = b"".join(b"\x00" + bytes(c for x in range(W) for c in pixel(x, y)) for y in range(H))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", W, H, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

def kitty(out):
    data = base64.b64encode(rgb_bytes()).decode()
    chunks = [data[i:i + 4096] for i in range(0, len(data), 4096)]
    for i, ch in enumerate(chunks):
        more = 1 if i < len(chunks) - 1 else 0
        ctrl = f"a=T,f=24,s={W},v={H},c=32,r=8,m={more}" if i == 0 else f"m={more}"
        out.write(f"\x1b_G{ctrl};{ch}\x1b\\")
    out.write("\n" * 9)

def sixel(out):
    colors = [RED, GREEN, BLUE, YELLOW, WHITE]
    out.write("\x1bPq")
    for i, (r, g, b) in enumerate(colors):
        out.write(f"#{i};2;{r * 100 // 255};{g * 100 // 255};{b * 100 // 255}")
    for band in range(0, H, 6):
        for ci, color in enumerate(colors):
            chars = []
            for x in range(W):
                bits = 0
                for dy in range(6):
                    y = band + dy
                    if y < H and pixel(x, y) == color:
                        bits |= 1 << dy
                chars.append(chr(63 + bits))
            out.write(f"#{ci}" + "".join(chars).rstrip("?") + "$")
        out.write("-")
    out.write("\x1b\\\n")

def iterm2(out):
    data = base64.b64encode(png_bytes()).decode()
    out.write(f"\x1b]1337;File=inline=1;width=32;height=8;preserveAspectRatio=0:{data}\a\n")

def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else ""
    fn = {"kitty": kitty, "sixel": sixel, "iterm2": iterm2}.get(mode)
    if not fn:
        print(__doc__)
        return 2
    out = sys.stdout
    out.write(f"--- {mode}: card should appear below (red/green/blue/yellow + white diagonal) ---\n")
    out.flush()
    fn(out)
    out.write(f"--- {mode}: end. Saw the card? yes/no ---\n")
    out.flush()
    return 0

if __name__ == "__main__":
    sys.exit(main())
