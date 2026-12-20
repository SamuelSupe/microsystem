"""Decode QEMU P6 or PNG frames and compare the client area under test."""
from pathlib import Path
import struct
import zlib


def ppm_token(blob, index):
    while index < len(blob):
        if blob[index:index + 1] == b"#":
            newline = blob.find(b"\n", index)
            index = len(blob) if newline < 0 else newline + 1
        elif blob[index:index + 1] in b" \t\r\n":
            index += 1
        else:
            break
    start = index
    while index < len(blob) and blob[index:index + 1] not in b" \t\r\n":
        index += 1
    if start == index:
        raise RuntimeError("truncated PPM header")
    return blob[start:index], index

def decode(path, expected_size=(1024, 768)):
    data = Path(path).read_bytes()
    if data.startswith(b"P6"):
        magic, cursor = ppm_token(data, 0)
        width_token, cursor = ppm_token(data, cursor)
        height_token, cursor = ppm_token(data, cursor)
        maxval_token, cursor = ppm_token(data, cursor)
        width, height, maxval = int(width_token), int(height_token), int(maxval_token)
        # The first pixel may itself start with a whitespace byte.
        if data[cursor:cursor + 1] not in b" \t\r\n":
            raise RuntimeError("missing PPM separator")
        cursor += 1
        pixels = data[cursor:cursor + width * height * 3]
        if ((width, height) != expected_size or magic != b"P6"
                or maxval != 255 or len(pixels) != width * height * 3):
            raise RuntimeError(f"invalid PPM screenshot: {path}")
        return width, height, pixels
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError(f"unsupported screenshot format: {path}")
    offset = 8
    width = height = bit_depth = color_type = interlace = None
    compressed = bytearray()
    while offset + 12 <= len(data):
        size = struct.unpack(">I", data[offset:offset + 4])[0]
        if offset + size + 12 > len(data):
            raise RuntimeError(f"truncated PNG: {path}")
        kind = data[offset + 4:offset + 8]
        chunk = data[offset + 8:offset + 8 + size]
        offset += size + 12
        if kind == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(">IIBBBBB", chunk)
        elif kind == b"IDAT":
            compressed.extend(chunk)
        elif kind == b"IEND":
            break
    channels = {2: 3, 6: 4}.get(color_type)
    if (width, height) != expected_size or (bit_depth, interlace) != (8, 0) or channels is None:
        raise RuntimeError(f"invalid PNG geometry/format: {path}")
    raw = zlib.decompress(bytes(compressed))
    stride = width * channels
    if len(raw) != height * (stride + 1):
        raise RuntimeError(f"invalid PNG payload: {path}")
    previous = bytearray(stride)
    pixels = bytearray()
    def paeth(a, b, c):
        estimate = a + b - c
        pa, pb, pc = abs(estimate - a), abs(estimate - b), abs(estimate - c)
        return a if pa <= pb and pa <= pc else (b if pb <= pc else c)
    cursor = 0
    for _ in range(height):
        filter_type = raw[cursor]
        row = bytearray(raw[cursor + 1:cursor + 1 + stride])
        cursor += stride + 1
        for index in range(stride):
            left = row[index - channels] if index >= channels else 0
            up = previous[index]
            up_left = previous[index - channels] if index >= channels else 0
            if filter_type == 1:
                row[index] = (row[index] + left) & 0xff
            elif filter_type == 2:
                row[index] = (row[index] + up) & 0xff
            elif filter_type == 3:
                row[index] = (row[index] + ((left + up) // 2)) & 0xff
            elif filter_type == 4:
                row[index] = (row[index] + paeth(left, up, up_left)) & 0xff
            elif filter_type != 0:
                raise RuntimeError(f"unsupported PNG filter: {filter_type}")
        pixels.extend(row)
        previous = row
    if channels == 4:
        pixels = b"".join(pixels[index:index + 3] for index in range(0, len(pixels), 4))
    return width, height, bytes(pixels)

def normalize_capture(path, expected_size=(1024, 768)):
    """Keep the main QMP artifact in PNG format across QEMU versions."""
    image = decode(path, expected_size)
    width, height, rgb = image
    colors = {pixel(image, x, y) for y in range(0, height, 16) for x in range(0, width, 16)}
    if len(colors) < 2:
        raise RuntimeError("screendump pixels lack visible color diversity")
    output = Path(path)
    with output.open("rb") as stream:
        ppm = stream.read(2) == b"P6"
    if ppm:
        def chunk(kind, payload):
            return (struct.pack(">I", len(payload)) + kind + payload
                    + struct.pack(">I", zlib.crc32(kind + payload) & 0xffffffff))
        header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
        stride = width * 3
        rows = b"".join(b"\0" + rgb[i:i + stride] for i in range(0, len(rgb), stride))
        output.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                           + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    return {"bytes": output.stat().st_size, "width": width, "height": height,
            "colors_sampled": len(colors), "source_format": "PPM-P6" if ppm else "PNG"}


def pixel(image, x, y):
    width, height, pixels = image
    if not (0 <= x < width and 0 <= y < height):
        raise RuntimeError(f"pixel out of range: {(x, y)}")
    offset = (y * width + x) * 3
    return tuple(pixels[offset:offset + 3])


def check_integer_scale(image, scale):
    """Check every replica, including stale rows when the scanout stride changes."""
    width, height, rgb = image
    if scale < 1 or width % scale or height % scale:
        raise RuntimeError(f"invalid integer scale {width}x{height} at {scale}x")
    if scale == 1:
        return
    stride = width * 3
    for y in range(0, height, scale):
        start = y * stride
        row = rgb[start:start + stride]
        for replica in range(1, scale):
            below = start + replica * stride
            if row != rgb[below:below + stride]:
                raise RuntimeError(f"unequal vertically scaled pixels at rows {y}, {y+replica}")
            for channel in range(3):
                if row[channel::scale * 3] != row[replica * 3 + channel::scale * 3]:
                    raise RuntimeError(f"unequal horizontally scaled pixels at row {y}")


def row_color_count(image, y, color):
    width, _, pixels = image
    offset = y * width * 3
    return sum(
        tuple(pixels[offset + x * 3:offset + x * 3 + 3]) == color
        for x in range(width)
    )


def crop_crc(image, x0, y0, x1, y1):
    width, height, pixels = image
    if not (0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height):
        raise RuntimeError(f"invalid stable-client crop: {(x0, y0, x1, y1)}")
    rows = []
    for y in range(y0, y1):
        start = (y * width + x0) * 3
        rows.append(pixels[start:start + (x1 - x0) * 3])
    return f"{zlib.crc32(b''.join(rows)) & 0xffffffff:08x}"
