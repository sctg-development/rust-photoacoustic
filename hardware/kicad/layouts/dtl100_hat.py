"""Placement of the DTL100 Raspberry Pi HAT (65 x 76 mm, no routing).

    $KICAD_APP/Frameworks/Python.framework/Versions/Current/bin/python3 \
        layouts/dtl100_hat.py dtl100-hat/dtl100-hat.net

Raspberry Pi HAT mechanics: 4 x M2.5 holes at 58 x 49 mm, 40-pin socket on the BOTTOM side
along the top edge with pin 1 at (8.37, 4.77). The board is longer than a standard HAT (65 x
56.5): the lower part overhangs the Pi and carries the two DTL100 ribbon connectors J5 and J3
(top side); everything else is placed by functional group.
"""
import os
import sys

import pcbnew

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "tools"))
import pcbgen as g  # noqa: E402

W, H = 65.0, 76.0   # the standard HAT is 65 x 56.5: the lower 19.5 mm overhang the Pi
PCB = os.path.join(HERE, "..", "dtl100-hat", "dtl100-hat.kicad_pcb")


def place_header():
    """40-pin socket on the bottom side with the HAT pin positions."""
    target = {"1": (8.37, 4.77), "2": (8.37, 2.23), "3": (10.91, 4.77)}
    fp = g.fps["J1"]
    for back in (True, False):
        for rot in (0, 90, 180, 270):
            fp.SetOrientationDegrees(rot)
            if back != fp.IsFlipped():
                g.flip(fp)
                fp.SetOrientationDegrees(rot)
            pads = {p.GetNumber(): p.GetPosition() for p in fp.Pads()}
            d = pcbnew.VECTOR2I(g.mm(target["1"][0]) - pads["1"].x, g.mm(target["1"][1]) - pads["1"].y)
            fp.Move(d)
            pads = {p.GetNumber(): p.GetPosition() for p in fp.Pads()}
            if all(abs(pcbnew.ToMM(pads[k].x) - tx) < 0.01 and abs(pcbnew.ToMM(pads[k].y) - ty) < 0.01
                   for k, (tx, ty) in target.items()):
                return back, rot
    raise RuntimeError("cannot orient the Raspberry Pi header")


def main():
    g.load(sys.argv[1], PCB)
    g.outline(W, H, 3.0)
    for name, (x, y) in {"H1": (3.5, 3.5), "H2": (61.5, 3.5), "H3": (3.5, 52.5), "H4": (61.5, 52.5),
                         "H5": (3.5, 72.5), "H6": (61.5, 72.5)}.items():
        g.hole(x, y, name)
    place_header()

    # ribbon connectors in the overhang (cables leave the board downwards). J5 has 13 rows, J3
    # 10: rotated so that their long axis is horizontal.
    g.place("J5", 28.0, 69.6, rot=90)
    g.place("J3", 24.0, 58.4, rot=90)
    g.text("J5 DTL100 CONTROL", 7.0, 65.6, 0.8)
    g.text("J3 DTL100 MEASURES", 7.0, 54.6, 0.8)
    g.text("DTL100 HAT", 40.0, 9.8, 1.2)

    # the other parts, by functional group, in the free area between header and connectors
    rest = [n for n in g.groups if n not in ("Raspberry Pi header", "DTL100 connectors")]
    left = g.pack_groups(rest, (8.5, 12.0, 63.5, 49.5))
    if left:
        left = g.pack_groups(left, (49.0, 54.6, 63.5, 73.5))
    if left:
        sys.exit(f"groups that do not fit: {left}")
    g.save()


main()
