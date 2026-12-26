"""Makes Tako's app icons from its logo, tako-app's assets/logo.svg: python3 packaging/icons/make.py

Needs Pillow. The results are committed; run it again only when the logo changes.
"""

import re
import xml.etree.ElementTree as ET
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
LOGO = HERE.parent.parent / "crates/tako-app/assets/logo.svg"
SVG = "{http://www.w3.org/2000/svg}"
SMOOTH = 4  # drawn this many times larger, then scaled down
TOP, BOTTOM = (22, 38, 74), (8, 13, 30)

# The plate's width and the logo's, as parts of the icon's.
MAC = (0.805, 0.58)  # macOS leaves room around an icon's plate
FULL = (0.96, 0.74)
SMALL = (1.0, 0.88)  # up to 32 px, where every pixel counts


def curve(d: str) -> list[tuple[float, float]]:
    """The points along the logo's outline: one M, then C, then Z, all absolute."""
    n = [float(v) for v in re.findall(r"-?[\d.]+", d)]
    points = list(zip(n[::2], n[1::2]))
    line = [points[0]]
    for i in range(1, len(points), 3):
        a, (b, c, e) = line[-1], points[i : i + 3]
        for step in range(1, 33):
            t = step / 32
            u = 1 - t
            w = (u**3, 3 * u * u * t, 3 * u * t * t, t**3)
            line.append(tuple(sum(k * p[xy] for k, p in zip(w, (a, b, c, e))) for xy in (0, 1)))
    return line


def gradient(size: tuple[int, int], start, end, stops) -> Image.Image:
    """`size` filled from `stops[0]` at `start` to `stops[1]` at `end`."""
    (x0, y0), (x1, y1) = start, end
    dx, dy = x1 - x0, y1 - y0
    length = dx * dx + dy * dy
    # Enough at a quarter of the size: it is smooth.
    small = Image.new("RGB", (max(size[0] // 4, 1), max(size[1] // 4, 1)))
    small.putdata([
        tuple(round(a + (b - a) * at) for a, b in zip(*stops))
        for y in range(small.height)
        for x in range(small.width)
        for at in [min(max(((x * 4 + 2 - x0) * dx + (y * 4 + 2 - y0) * dy) / length, 0), 1)]
    ])
    return small.resize(size, Image.BICUBIC)


def logo(width: int) -> Image.Image:
    """The logo, `width` pixels wide."""
    root = ET.parse(LOGO).getroot()
    _, _, w, h = map(float, root.get("viewBox").split())
    scale = width * SMOOTH / w
    size = (width * SMOOTH, round(h * scale))
    fills = {
        g.get("id"): (
            [float(g.get(k)) for k in ("x1", "y1", "x2", "y2")],
            [tuple(bytes.fromhex(s.get("stop-color")[1:])) for s in g],
        )
        for g in root.iter(f"{SVG}linearGradient")
    }
    out = Image.new("RGBA", size)
    for group in root.findall(f"{SVG}g"):
        (x0, y0, x1, y1), stops = fills[group.get("fill")[5:-1]]
        for shape in group:
            mask = Image.new("L", size)
            draw = ImageDraw.Draw(mask)
            if shape.tag == f"{SVG}path":
                draw.polygon([(x * scale, y * scale) for x, y in curve(shape.get("d"))], fill=255)
                box = (0, 0, *size)
            else:
                cx, cy, r = (float(shape.get(k)) * scale for k in ("cx", "cy", "r"))
                draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=255)
                box = (int(cx - r), int(cy - r), int(cx + r) + 2, int(cy + r) + 2)
            if group.get("fill") == "url(#body)":  # in the logo's own units
                colour = gradient(size, (0, y0 * scale), (0, y1 * scale), stops)
            else:  # over each dot
                side = (box[2] - box[0], box[3] - box[1])
                part = gradient(side, (x0 * side[0], y0 * side[1]), (x1 * side[0], y1 * side[1]), stops)
                colour = Image.new("RGB", size)
                colour.paste(part, box[:2])
            out.paste(colour, mask=mask)
    return out.resize((width, round(h * width / w)), Image.LANCZOS)


def icon(size: int, look: tuple[float, float]) -> Image.Image:
    """The logo on its plate, `size` pixels wide."""
    plate, mark = look
    big = size * SMOOTH
    colours = Image.new("RGB", (1, size))
    colours.putdata([
        tuple(round(a + (b - a) * y / size) for a, b in zip(TOP, BOTTOM)) for y in range(size)
    ])
    mask = Image.new("L", (big, big))
    edge = big * (1 - plate) / 2
    ImageDraw.Draw(mask).rounded_rectangle(
        (edge, edge, big - edge - 1, big - edge - 1), radius=big * plate * 0.225, fill=255
    )
    out = Image.new("RGBA", (size, size))
    out.paste(colours.resize((size, size)), mask=mask.resize((size, size), Image.LANCZOS))
    picture = logo(round(size * mark))
    out.alpha_composite(picture, ((size - picture.width) // 2, (size - picture.height) // 2))
    return out


if __name__ == "__main__":
    icon(512, FULL).save(HERE / "tako.png", optimize=True)
    sizes = [icon(n, SMALL if n <= 32 else FULL) for n in (16, 24, 32, 48, 64, 128, 256)]
    sizes[-1].save(HERE / "tako.ico", sizes=[i.size for i in sizes], append_images=sizes[:-1])
    icon(1024, MAC).save(HERE / "tako.icns")
