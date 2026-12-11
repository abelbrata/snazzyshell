"""Make assets/snazzyshell.ico from assets/snazzyshell-icon.png.

The picture is cut to its visible part, made square with a little room
around it, and saved at the sizes Windows asks for.
"""
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parent.parent
picture = Image.open(root / "assets" / "snazzyshell-icon.png").convert("RGBA")
# Leave out the faint specks around the picture.
solid = picture.getchannel("A").point(lambda value: 255 if value > 40 else 0)
picture = picture.crop(solid.getbbox())
side = round(max(picture.size) * 1.04)
square = Image.new("RGBA", (side, side), (0, 0, 0, 0))
square.paste(picture, ((side - picture.width) // 2, (side - picture.height) // 2))
square = square.resize((256, 256), Image.LANCZOS)
sizes = [(16, 16), (20, 20), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (128, 128), (256, 256)]
square.save(root / "assets" / "snazzyshell.ico", sizes=sizes)
print((root / "assets" / "snazzyshell.ico").stat().st_size, "bytes")
