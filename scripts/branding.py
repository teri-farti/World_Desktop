"""Render release icons from the SVG. Requires resvg-py and Pillow."""
from io import BytesIO
from pathlib import Path
import xml.etree.ElementTree as ET

from PIL import Image, ImageChops
from resvg_py import svg_to_bytes

ROOT = Path(__file__).resolve().parents[1]
BRAND = ROOT / "assets/branding"
RES = ROOT / "app/android/app/src/main/res"
RUNNER = ROOT / "app/windows/runner/resources"
SVG = (BRAND / "world_desktop_icon.svg").read_text(encoding="utf-8")
ET.register_namespace("", "http://www.w3.org/2000/svg")


def render(path, size, layer="full"):
    svg = ET.fromstring(SVG)
    if layer != "full":
        svg.remove(svg.find(".//*[@id='tile']"))
        if layer == "adaptive":
            svg.set("viewBox", "-12 -12 152 152")
        else:
            svg.set("viewBox", "14 14 100 100")
    path.parent.mkdir(parents=True, exist_ok=True)
    data = svg_to_bytes(svg_string=ET.tostring(svg, encoding="unicode"), width=size, height=size)
    if layer == "status":
        # Convert the mint continents to cutouts for Android's tinted icons.
        image = Image.open(BytesIO(data)).convert("RGBA")
        alpha = image.getchannel("R").point(lambda r: max(0, 255 - r * 255 / 174))
        mask = Image.new("RGBA", image.size, "white")
        mask.putalpha(ImageChops.multiply(alpha, image.getchannel("A")))
        mask.save(path)
        return mask
    path.write_bytes(data)
    return Image.open(BytesIO(data))


master = render(BRAND / "world_desktop_icon.png", 1024)
sizes = [16, 24, 32, 48, 64, 128, 256, 512]
icons = [render(BRAND / f"{n}.png", n) for n in sizes]
master.save(RUNNER / "app_icon.ico", sizes=[(n, n) for n in sizes[:-1]], append_images=icons)
render(ROOT / "app/assets/planet.png", 192)
# Inno Setup uses a white wizard header.
wizard = Image.new("RGB", (110, 110), "white")
logo = icons[5].resize((96, 96), Image.Resampling.LANCZOS)
wizard.paste(logo, (7, 7), logo)
wizard.save(BRAND / "wizard.bmp")

for dpi, scale in zip(("mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"), (1, 1.5, 2, 3, 4)):
    render(RES / f"mipmap-{dpi}/ic_launcher.png", int(48 * scale))
    render(RES / f"mipmap-{dpi}/ic_launcher_foreground.png", int(108 * scale), "adaptive")
    render(RES / f"drawable-{dpi}/ic_stat_world.png", int(24 * scale), "status")
