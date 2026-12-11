"""Make the small copies of assets/Finder-Icon.png that the program carries.

The picture is cut to its visible part, made square, and saved at 256, 32
and 16 pixels as assets/files-256.png, files-32.png and files-16.png.
"""
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parent.parent
picture = Image.open(root / "assets" / "Finder-Icon.png").convert("RGBA")
# Leave out the faint specks around the picture.
solid = picture.getchannel("A").point(lambda value: 255 if value > 40 else 0)
picture = picture.crop(solid.getbbox())
side = max(picture.size)
square = Image.new("RGBA", (side, side), (0, 0, 0, 0))
square.paste(picture, ((side - picture.width) // 2, (side - picture.height) // 2))
for size in (256, 32, 16):
    square.resize((size, size), Image.LANCZOS).save(root / "assets" / f"files-{size}.png", optimize=True)
    print(size, (root / "assets" / f"files-{size}.png").stat().st_size, "bytes")
