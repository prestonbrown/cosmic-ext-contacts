#!/usr/bin/env python3
"""Writes the app icons into res/: the 128x128 color icon and the 16x16 symbolic one.

The color icon follows the grid of the other cosmic-ext app icons (rounded tile, glow, orbit
ring with a moon, white, pale blue and navy glyph colors) with its own tile color.

    scripts/make-icons.py [output folder]
"""
import pathlib
import sys

APP_ID = "io.github.prestonbrown.cosmic_ext_contacts"
WHITE, PALE, INK = "#f4f7fd", "#c3cee6", "#16213f"
MOON_LEFT = (26.5, 99.2)


def icon(top, bottom, accent, moon, glyph):
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>
    <clipPath id="clip"><rect x="6" y="6" width="116" height="116" rx="28"/></clipPath>
  </defs>
  <rect x="6" y="6" width="116" height="116" rx="28" fill="url(#tile)"/>
  <g clip-path="url(#clip)">
    <rect x="6" y="6" width="116" height="116" fill="url(#glow)"/>
    <ellipse cx="64" cy="64" rx="66" ry="25" transform="rotate(-24 64 64)" fill="none" stroke="{WHITE}" stroke-opacity=".3" stroke-width="2.5"/>
  </g>
  <circle cx="{moon[0]}" cy="{moon[1]}" r="5.5" fill="{accent}"/>
{glyph.strip(chr(10))}
</svg>
"""



def glyph(a):
    """A contact book: index tabs on the right edge, a person on the page."""
    tabs = "".join(
        f'<rect x="84" y="{y}" width="22" height="12" rx="5" fill="{c}" stroke="{INK}" stroke-width="3.5"/>'
        for y, c in ((35, a), (53, PALE), (71, a))
    )
    return f"""
  <g transform="translate(-3 0)">
  {tabs}
  <rect x="32" y="24" width="62" height="80" rx="9" fill="{INK}"/>
  <rect x="37" y="29" width="52" height="70" rx="5" fill="{WHITE}"/>
  <clipPath id="page"><rect x="37" y="29" width="52" height="70" rx="5"/></clipPath>
  <g clip-path="url(#page)">
    <path d="M42 99C42 77 84 77 84 99Z" fill="{PALE}"/>
  </g>
  <circle cx="63" cy="55" r="11" fill="{a}"/>
  </g>
"""


SYMBOLIC = """<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">
  <rect x="2.75" y="1.75" width="9" height="12.5" rx="1.5" fill="none" stroke="#000" stroke-width="1.5"/>
  <circle cx="7.25" cy="6" r="1.75"/>
  <path d="M4.5 11.5C4.5 9.25 10 9.25 10 11.5Z"/>
  <path d="M12.75 4h1.5M12.75 7.25h1.5M12.75 10.5h1.5" stroke="#000" stroke-width="1.5" stroke-linecap="round"/>
</svg>
"""

out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else pathlib.Path(__file__).parent.parent / "res")
out.mkdir(parents=True, exist_ok=True)
(out / f"{APP_ID}.svg").write_text(icon("#c2487f", "#5a1740", "#ffb3d9", MOON_LEFT, glyph("#ffb3d9")))
(out / f"{APP_ID}-symbolic.svg").write_text(SYMBOLIC)
