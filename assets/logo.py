"""Generate the minimal code logo (monochrome dot-matrix) as SVG, optionally PNG.

    python assets/logo.py            # SVGs only (standard library)
    python assets/logo.py --png      # also PNGs (needs Pillow)

Every glyph sits on a dot grid: lit dots form the letters, tiny unlit dots fill
the rest of the matrix -- the tokens we did not spend.
"""
from __future__ import annotations

import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent

# 8-row dot-matrix glyphs ('#' = lit, '.' = unlit). Row 7 is the descender row.
GLYPHS: dict[str, list[str]] = {
    "m": [".....", ".....", "####.", "#.#.#", "#.#.#", "#.#.#", "#.#.#", "....."],
    "i": [".#.", "...", "##.", ".#.", ".#.", ".#.", "###", "..."],
    "n": [".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#", "....."],
    "a": [".....", ".....", ".###.", "....#", ".####", "#...#", ".####", "....."],
    "l": ["##.", ".#.", ".#.", ".#.", ".#.", ".#.", "###", "..."],
    "c": [".....", ".....", ".####", "#....", "#....", "#....", ".####", "....."],
    "o": [".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.", "....."],
    "d": ["....#", "....#", ".####", "#...#", "#...#", "#...#", ".####", "....."],
    "e": [".....", ".....", ".###.", "#...#", "#####", "#....", ".####", "....."],
    "_": ["....", "....", "....", "....", "....", "....", "....", "####"],  # cursor
    " ": ["..", "..", "..", "..", "..", "..", "..", ".."],
}

# Square mark: ">_" on a 7x7 field (framed, with one empty cell of margin).
MARK = [
    "#......",
    ".#.....",
    "..#....",
    "...#...",
    "..#....",
    ".#.....",
    "#...###",
]

PITCH = 20.0  # grid spacing in SVG user units
R_ON = 0.40 * PITCH  # lit dot radius
R_OFF = 0.085 * PITCH  # unlit dot radius

Cell = bool | None  # True lit, False unlit dot, None nothing
Bitmap = list[list[Cell]]


def layout(text: str, gap: int = 1) -> Bitmap:
    rows = len(next(iter(GLYPHS.values())))
    cols: list[list[Cell]] = []
    for idx, ch in enumerate(text):
        glyph = GLYPHS[ch]
        for x in range(len(glyph[0])):
            cols.append([glyph[y][x] == "#" for y in range(rows)])
        if idx != len(text) - 1:
            cols.extend([[False] * rows for _ in range(gap)])
    return [[cols[x][y] for x in range(len(cols))] for y in range(rows)]


def pad(bitmap: Bitmap, px: int, py: int, fill: Cell = False) -> Bitmap:
    width = len(bitmap[0]) + 2 * px
    rows = [[fill] * width for _ in range(py)]
    rows += [[fill] * px + row + [fill] * px for row in bitmap]
    rows += [[fill] * width for _ in range(py)]
    return rows


def dots(bitmap: Bitmap):
    for y, row in enumerate(bitmap):
        for x, cell in enumerate(row):
            if cell is not None:
                yield (x + 0.5) * PITCH, (y + 0.5) * PITCH, cell


def frame_geometry(w: float, h: float) -> tuple[float, float, float]:
    """inset, corner radius, stroke width for the mark's frame."""
    return PITCH * 0.25, PITCH * 1.6, PITCH * 0.18


def svg(bitmap: Bitmap, color: str, title: str, frame: bool = False) -> str:
    w, h = len(bitmap[0]) * PITCH, len(bitmap) * PITCH
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:g} {h:g}" width="{w:g}" height="{h:g}" '
        f'role="img" aria-label="{title}">',
        f"<title>{title}</title>",
        f'<g fill="{color}">',
    ]
    out += [f'<circle cx="{cx:g}" cy="{cy:g}" r="{R_ON if on else R_OFF:g}"/>' for cx, cy, on in dots(bitmap)]
    out.append("</g>")
    if frame:
        inset, radius, stroke = frame_geometry(w, h)
        out.append(
            f'<rect x="{inset:g}" y="{inset:g}" width="{w - 2 * inset:g}" height="{h - 2 * inset:g}" '
            f'rx="{radius:g}" fill="none" stroke="{color}" stroke-width="{stroke:g}"/>'
        )
    out.append("</svg>")
    return "\n".join(out) + "\n"


def png(bitmap: Bitmap, path: Path, fg, bg, size=None, scale: float = 1.0, frame: bool = False, margin: float = 0) -> None:
    from PIL import Image, ImageDraw  # optional dependency

    w, h = len(bitmap[0]) * PITCH, len(bitmap) * PITCH
    if size:  # fit inside a fixed canvas
        scale = min((size[0] - 2 * margin) / w, (size[1] - 2 * margin) / h)
        cw, ch = size
    else:
        cw, ch = w * scale, h * scale
    ss = 4  # supersampling for smooth dots
    k = scale * ss
    img = Image.new("RGBA", (round(cw * ss), round(ch * ss)), bg)
    draw = ImageDraw.Draw(img)
    ox, oy = (cw * ss - w * k) / 2, (ch * ss - h * k) / 2
    for cx, cy, on in dots(bitmap):
        r = (R_ON if on else R_OFF) * k
        x, y = ox + cx * k, oy + cy * k
        draw.ellipse([x - r, y - r, x + r, y + r], fill=fg)
    if frame:
        inset, radius, stroke = (v * k for v in frame_geometry(w, h))
        draw.rounded_rectangle([ox + inset, oy + inset, ox + w * k - inset, oy + h * k - inset],
                               radius=radius, outline=fg, width=max(1, round(stroke)))
    img.resize((round(cw), round(ch)), Image.LANCZOS).save(path)


def main() -> None:
    banner = pad(layout("minimal code_"), 2, 2)
    mark = pad([[c == "#" for c in row] for row in MARK], 1, 1, fill=None)

    for theme, color in (("light", "#000000"), ("dark", "#ffffff")):
        (OUT / f"logo-{theme}.svg").write_text(svg(banner, color, "minimal code"), encoding="utf-8")
        (OUT / f"mark-{theme}.svg").write_text(svg(mark, color, "minimal code", frame=True), encoding="utf-8")

    if "--png" in sys.argv:
        black, white, clear = (0, 0, 0, 255), (255, 255, 255, 255), (0, 0, 0, 0)
        png(banner, OUT / "logo-light.png", black, clear)
        png(banner, OUT / "logo-dark.png", white, clear)
        png(mark, OUT / "mark.png", black, white, size=(512, 512), margin=24, frame=True)
        png(banner, OUT / "social-preview.png", white, black, size=(1280, 640), margin=110)

    print("wrote", ", ".join(sorted(p.name for p in OUT.iterdir() if p.suffix in {".svg", ".png"})))


if __name__ == "__main__":
    main()
