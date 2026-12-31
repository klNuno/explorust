#!/usr/bin/env python3
"""Draws the README's charts, light and dark: `python3 tools/readme-charts.py` writes docs/*.svg.

The figures are medians measured with the released build and with Explorer on the same machine,
with the same files and the same key presses. Measure both again before you change one.
"""

from pathlib import Path

DOCS = Path(__file__).resolve().parent.parent / "docs"
WIDTH, LEFT, PAD = 840, 280, 24
FONT = "'Segoe UI Variable Text','Segoe UI',system-ui,-apple-system,'Helvetica Neue',sans-serif"

# (what, detail, explorust ms, Explorer ms)
TIMES = [
    ("Open Start", "from the Windows key", 202, 305),
    ("Search", "from the last letter typed", 21, 226),
    ("Open a folder window", "from Win+E", 365, 648),
    ("The first one after sign-in", "from Win+E", 412, 1058),
]
# (name, [(part, MB)])
MEMORY = [
    ("explorust", [("the whole shell", 87), ("file index", 15), ("helpers", 8)]),
    ("Explorer", [("explorer.exe", 112), ("Start", 66), ("Search", 41)]),
]

THEMES = {
    "light": dict(card="#f6f8fa", text="#1f2328", quiet="#59636e", rule="#d1d9e0", ours=["#0067c0", "#4a97d9", "#93c1e8"], theirs=["#7d8590", "#a1a8b0", "#c4c9ce"]),
    "dark": dict(card="#151b23", text="#f0f6fc", quiet="#9198a1", rule="#3d444d", ours=["#4cc2ff", "#3490c0", "#27658a"], theirs=["#8b949e", "#6a727b", "#4c535b"]),
}


def svg(c, height, title, body, style=""):
    # The card has its own background: a reader on GitHub's dark theme and a light system gets the
    # light chart on a dark page.
    height += 2 * PAD
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{WIDTH}" height="{height}" viewBox="0 0 {WIDTH} {height}" '
        f'role="img" font-family="{FONT}"><title>{title}</title>'
        f'<style>text{{font-size:15px}}.b{{font-size:17px;font-weight:600}}{style}</style>\n'
        f'<rect width="{WIDTH}" height="{height}" rx="12" fill="{c["card"]}"/>\n<g transform="translate(0 {PAD})">\n{body}\n</g>\n</svg>\n'
    )


def text(x, y, content, fill, cls="", anchor="start"):
    c = f' class="{cls}"' if cls else ""
    a = f' text-anchor="{anchor}"' if anchor != "start" else ""
    return f'<text x="{x:g}" y="{y:g}" fill="{fill}"{c}{a}>{content}</text>'


def times(c):
    per_ms, bar, row, top = 0.44, 17, 74, 0
    out = []
    bottom = top + row * len(TIMES) - 18
    out.append(f'<path d="M{LEFT} {bottom + 2}H{LEFT + 1100 * per_ms:g}" stroke="{c["rule"]}"/>')
    for ms in range(0, 1001, 250):
        x = LEFT + ms * per_ms
        out.append(f'<path d="M{x:g} {bottom + 2}v7" stroke="{c["quiet"]}"/>')
        out.append(text(x, bottom + 28, f"{ms} ms" if ms else "0", c["quiet"], anchor="middle"))
    for i, (what, detail, ours, theirs) in enumerate(TIMES):
        y = top + 6 + i * row
        out.append(text(PAD, y + 15, what, c["text"], "b"))
        out.append(text(PAD, y + 36, detail, c["quiet"]))
        for j, (name, ms, color) in enumerate((("explorust", ours, c["ours"][0]), ("Explorer", theirs, c["theirs"][0]))):
            by, w = y + j * (bar + 4), ms * per_ms
            # Each bar fills in the time it stands for.
            out.append(f'<path class="g" style="animation-duration:{ms}ms" d="M{LEFT} {by}h{w - 3:g}a3 3 0 0 1 3 3v{bar - 6}a3 3 0 0 1 -3 3h-{w - 3:g}z" fill="{color}"/>')
            label = f"{ms} ms" + (f" {name}" if i == 0 else "")
            out.append(text(LEFT + w + 8, by + 14, label, c["text"] if j == 0 else c["quiet"]))
    title = "Time to open, explorust and Explorer: " + "; ".join(f"{w.lower()} {o} ms and {t} ms" for w, _, o, t in TIMES)
    style = (
        f".g{{transform-origin:{LEFT}px 0;animation:g linear .4s both}}@keyframes g{{from{{transform:scaleX(0)}}}}"
        "@media(prefers-reduced-motion:reduce){.g{animation:none}}"
    )
    return svg(c, bottom + 32, title, "\n".join(out), style)


def memory(c):
    side, pitch, rows = 10, 12, 5
    out, y = [], 0
    for name, parts in MEMORY:
        shades = c["ours"] if name == "explorust" else c["theirs"]
        total = sum(mb for _, mb in parts)
        out.append(text(PAD, y + 14, name, c["text"], "b"))
        out.append(text(PAD, y + 35, f"{total} MB", c["quiet"]))
        n = 0
        for (_, mb), shade in zip(parts, shades):
            d = "".join(f"M{LEFT + k // rows * pitch} {y + k % rows * pitch}h{side}v{side}h-{side}z" for k in range(n, n + mb))
            out.append(f'<path d="{d}" fill="{shade}"/>')
            n += mb
        x = LEFT
        for (part, mb), shade in zip(parts, shades):
            out.append(f'<path d="M{x} {y + 74}h{side}v{side}h-{side}z" fill="{shade}"/>')
            out.append(text(x + 16, y + 84, f"{part} {mb}", c["quiet"]))
            x += 30 + round(7.6 * len(f"{part} {mb}"))
        y += 112
    title = "Memory in use, one square for one MB: " + "; ".join(f"{n} {sum(m for _, m in p)} MB" for n, p in MEMORY)
    return svg(c, y - 26, title, "\n".join(out))


for theme, colors in THEMES.items():
    (DOCS / f"speed-{theme}.svg").write_text(times(colors))
    (DOCS / f"memory-{theme}.svg").write_text(memory(colors))
