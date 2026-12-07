"""GG monogram: two G letters as git lanes with commit dots.
The second G branches off the foot of the first (diagonal, like a graph).
Usage: python3 generate_gg.py gitgud.svg [radius]
"""
import math, sys

R = float(sys.argv[2]) if len(sys.argv) > 2 else 78   # G radius
W = 28            # lane width
DOT = 20          # commit dot radius
RING = 10         # tile-coloured ring around dots
OPEN = 46         # G opening (deg above the bar)
DX, DY = 160, 150 # offset of the second G


def pt(c, ang, r=None):
    r = R if r is None else r
    a = math.radians(ang)
    return c[0] + r * math.cos(a), c[1] - r * math.sin(a)


def g_letter(c):
    s = pt(c, OPEN)
    e = pt(c, 0)
    bar = (c[0] + 4, e[1])
    path = f"M{s[0]:.1f} {s[1]:.1f} A{R} {R} 0 1 0 {e[0]:.1f} {e[1]:.1f} L{bar[0]:.1f} {bar[1]:.1f}"
    return path, s, bar


# centre the pair in the tile
c1 = (256 - DX / 2, 256 - DY / 2)
c2 = (256 + DX / 2, 256 + DY / 2)
p1, tip1, bar1 = g_letter(c1)
p2, tip2, bar2 = g_letter(c2)

# branch: from the foot of G1, sideways then into the left side of G2
foot1 = pt(c1, 270)
left2 = pt(c2, 180)
# foot1 is (c1x, c1y+R); left2 is (c2x-R, c2y)
branch = f"M{foot1[0]:.1f} {foot1[1]:.1f} Q{foot1[0]:.1f} {left2[1]:.1f} {left2[0]:.1f} {left2[1]:.1f}"

bg, fg = "#000000", "#ffffff"
dots = [tip1, bar1, foot1, tip2, bar2, left2]
svg = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <title>GitGud</title>
  <rect x="16" y="16" width="480" height="480" rx="112" fill="{bg}"/>
  <g fill="none" stroke="{fg}" stroke-width="{W}" stroke-linecap="round" stroke-linejoin="round">
    <path d="{branch}"/>
    <path d="{p1}"/>
    <path d="{p2}"/>
  </g>
  <g fill="{fg}" stroke="{bg}" stroke-width="{RING}">
''' + "\n".join(f'    <circle cx="{x:.1f}" cy="{y:.1f}" r="{DOT}"/>' for x, y in dots) + '''
  </g>
</svg>
'''
open(sys.argv[1], "w").write(svg)
