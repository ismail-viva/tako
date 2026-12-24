"""Makes Tako's app icons from the octopus in tako-app's assets: python3 packaging/icons/make.py

Needs Pillow. The results are committed; run it again only when the picture changes.
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
PICTURE = HERE.parent.parent / "crates/tako-app/assets/builtin/octopus.png"
SIZE = 1024
MARGIN = 100  # macOS leaves this much around an icon's plate
TOP, BOTTOM = (46, 38, 84), (22, 20, 40)


def icon() -> Image.Image:
    plate = Image.new("RGBA", (SIZE, SIZE))
    draw = ImageDraw.Draw(plate)
    for y in range(SIZE):
        at = y / SIZE
        colour = tuple(round(a + (b - a) * at) for a, b in zip(TOP, BOTTOM))
        draw.line([(0, y), (SIZE, y)], fill=(*colour, 255))
    mask = Image.new("L", (SIZE * 2, SIZE * 2))
    edge = (MARGIN * 2, MARGIN * 2, (SIZE - MARGIN) * 2, (SIZE - MARGIN) * 2)
    ImageDraw.Draw(mask).rounded_rectangle(edge, radius=370, fill=255)
    out = Image.new("RGBA", (SIZE, SIZE))
    out.paste(plate, mask=mask.resize((SIZE, SIZE), Image.LANCZOS))
    picture = Image.open(PICTURE).convert("RGBA")
    picture = picture.crop(picture.getbbox())
    width = 680
    picture = picture.resize((width, picture.height * width // picture.width), Image.LANCZOS)
    out.alpha_composite(picture, ((SIZE - width) // 2, (SIZE - picture.height) // 2 - 10))
    return out


if __name__ == "__main__":
    big = icon()
    big.resize((512, 512), Image.LANCZOS).save(HERE / "tako.png", optimize=True)
    big.save(HERE / "tako.ico", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])
    big.save(HERE / "tako.icns")
