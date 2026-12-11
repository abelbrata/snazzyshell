"""Make assets/pear.mask from assets/pear-logo.png.

The picture has a black pear on a painted checkerboard, not on a
see-through background. This keeps the dark pixels of the left half and
writes them as a 96 x 96 grid of bytes: 0 is empty, 255 is pear.
"""
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parent.parent
picture = Image.open(root / "assets" / "pear-logo.png").convert("L")
left = picture.crop((0, 0, picture.width // 2, picture.height))
shape = left.point(lambda value: 255 if value < 90 else 0)
box = shape.getbbox()
shape = shape.crop(box)
side = max(shape.size) + 8
square = Image.new("L", (side, side), 0)
square.paste(shape, ((side - shape.width) // 2, (side - shape.height) // 2))
small = square.resize((96, 96), Image.LANCZOS)
(root / "assets" / "pear.mask").write_bytes(small.tobytes())
print("wrote", len(small.tobytes()), "bytes")
