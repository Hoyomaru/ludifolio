# python mark.py in.png out.png "x0,y0,x1,y1,label;..." [crop x0,y0,x1,y1]
import sys
from PIL import Image, ImageDraw, ImageFont

src, out, boxes = sys.argv[1], sys.argv[2], sys.argv[3]
crop = sys.argv[4] if len(sys.argv) > 4 else None
im = Image.open(src).convert("RGB")
d = ImageDraw.Draw(im)
font = ImageFont.truetype("C:/Windows/Fonts/arialbd.ttf", 18)
RED = (220, 38, 38)
for b in boxes.split(";"):
    x0, y0, x1, y1, label = b.split(",")
    x0, y0, x1, y1 = map(int, (x0, y0, x1, y1))
    d.rounded_rectangle((x0, y0, x1, y1), radius=8, outline=RED, width=4)
    if label:
        r = 14
        cx, cy = x0 - 4, y0 - 4
        d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=RED)
        d.text((cx, cy), label, fill="white", font=font, anchor="mm")
if crop:
    im = im.crop(tuple(map(int, crop.split(","))))
im.save(out, optimize=True)
