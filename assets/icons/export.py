"""Rebuild the checked-in app icons. Requires Pillow and resvg-py."""

from io import BytesIO
from pathlib import Path
from struct import pack

from PIL import Image
from resvg_py import svg_to_bytes

ICONS = Path(__file__).resolve().parent
SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)


def render(name, size):
    return svg_to_bytes(
        svg_path=str(ICONS / f"slktr-{name}.svg"),
        width=size,
        height=size,
        skip_system_fonts=True,
    )


def icon_bitmap(png, size):
    # Windows loads the title-bar and taskbar images as 32-bit DIBs. ICO
    # bitmaps contain bottom-up BGRA pixels followed by a 1-bit AND mask.
    with Image.open(BytesIO(png)) as source:
        image = source.convert("RGBA")
    pixels = image.tobytes("raw", "BGRA", 0, -1)
    mask = image.getchannel("A").point([255] + [0] * 255, "1")
    mask_stride = ((size + 31) // 32) * 4
    transparency = mask.tobytes("raw", "1", mask_stride, -1)
    header = pack("<IiiHH6I", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    return header + pixels + transparency


def main():
    assets = ICONS.parent
    full_size = render("color-faders", 256)
    (assets / "slktr-icon.png").write_bytes(full_size)
    (ICONS / "slktr-color-faders.png").write_bytes(full_size)
    for variant in ("color", "mono", "light"):
        (ICONS / f"slktr-{variant}.png").write_bytes(render(variant, 256))

    directory = [pack("<HHH", 0, 1, len(SIZES))]
    payloads = []
    offset = 6 + 16 * len(SIZES)
    for size in SIZES:
        if size == 256:
            payload = full_size
        else:
            drawing = "small" if size <= 24 else "color-faders"
            payload = icon_bitmap(render(drawing, size), size)
        dimension = size % 256  # ICO stores a 256-pixel dimension as zero.
        directory.append(pack("<BBBBHHII", dimension, dimension, 0, 0, 1, 32, len(payload), offset))
        payloads.append(payload)
        offset += len(payload)
    (assets / "slktr.ico").write_bytes(b"".join(directory + payloads))


if __name__ == "__main__":
    main()
