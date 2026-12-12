"""Regenerate the embedded printable ASCII coverage tables (Pillow 13)."""
from pathlib import Path
from struct import pack
from sys import argv

from PIL import ImageFont


def build(source, size, baseline, advance=None):
    font = ImageFont.truetype(str(source), size, layout_engine=ImageFont.Layout.BASIC)
    data = bytearray()
    table = bytearray()
    for code in range(32, 127):
        char = chr(code)
        mask, (x, y) = font.getmask2(char, mode="L", anchor="ls")
        width, height = mask.size
        step = advance or round(font.getlength(char))
        # 8-byte per-glyph directory. Offsets are relative to the first
        # coverage byte, and bearings are relative to the top of a line.
        table.extend(pack("<HbbBBBB", len(data), x, baseline + y, width, height, step, 0))
        coverage = [(alpha + 8) // 17 for alpha in mask]
        if len(coverage) % 2:
            coverage.append(0)
        data.extend((a << 4) | b for a, b in zip(coverage[::2], coverage[1::2]))
    return table + data


if __name__ == "__main__":
    root = Path(argv[1]) if len(argv) > 1 else Path("/usr/share/fonts/truetype")
    for name, source, size, baseline, step in [
        ("body", "lato/Lato-Regular.ttf", 14, 14, None),
        ("label", "lato/Lato-Bold.ttf", 14, 14, None),
        ("caption", "lato/Lato-Semibold.ttf", 12, 12, None),
        ("number", "lato/Lato-Heavy.ttf", 22, 20, None),
        ("mono", "dejavu/DejaVuSansMono.ttf", 14, 14, 9),
    ]:
        output = Path(__file__).with_name(name + ".glyphs")
        output.write_bytes(build(root / source, size, baseline, step))
