"""Placement of the DTL100 USB interface board (80 x 84 mm, no routing).

    $KICAD_APP/Frameworks/Python.framework/Versions/Current/bin/python3 \
        layouts/dtl100_usb.py dtl100-usb/dtl100-usb.net

The USB-C receptacle is centred on the top edge; the two DTL100 ribbon connectors (J5 control,
J3 measures) are at the bottom edge; the other parts are placed by functional group between
them. Four M3 holes in the corners.
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "tools"))
import pcbgen as g  # noqa: E402

W, H = 80.0, 84.0
PCB = os.path.join(HERE, "..", "dtl100-usb", "dtl100-usb.kicad_pcb")


def main():
    g.load(sys.argv[1], PCB)
    g.outline(W, H, 3.0)
    for name, (x, y) in {"H1": (3.5, 3.5), "H2": (W - 3.5, 3.5), "H3": (3.5, H - 3.5),
                         "H4": (W - 3.5, H - 3.5)}.items():
        g.hole(x, y, name, "MountingHole_3.2mm_M3")

    # USB-C on the top edge: the receptacle opening must stick out of the board edge, so the
    # footprint is rotated until its courtyard touches y = 0; the orientation is checked on the render.
    # The footprint has its signal pads on the -y side and the receptacle opening on the +y side:
    # rotated by 180 degrees the opening faces the board edge and the pads are inside the board.
    g.place("J1", W / 2, 4.0, rot=180)
    jb = g.box("J1")
    g.place("J1", W / 2, 4.0 + (-0.6 - jb[1]), rot=180)   # courtyard front 0.6 mm outside the edge
    # ribbon connectors at the bottom (rotated: long axis horizontal)
    g.place("J5", 28.0, H - 6.4, rot=90)
    g.place("J3", 24.0, H - 17.6, rot=90)
    g.text("J5 DTL100 CONTROL", 17.0, H - 12.0, 0.8)
    g.text("J3 DTL100 MEASURES", 17.0, H - 23.0, 0.8)
    g.text("DTL100 USB", 20.0, 8.0, 1.2)

    # the USB-C support parts (CC resistors, ESD protection, D+/D- resistors) sit right next to
    # the receptacle, which is placed above and must not be moved by the packer.
    g.groups["USB-C"].remove("J1")
    if g.pack_groups(["USB-C"], (W / 2 + 8.0, 3.0, W - 4.0, 15.0)):
        sys.exit("USB-C support parts do not fit")
    rest = [n for n in g.groups if n not in ("DTL100 connectors", "USB-C")]
    left = g.pack_groups(rest, (8.5, 16.0, W - 3.0, H - 28.5))
    if left:
        left = g.pack_groups(left, (50.0, H - 28.0, W - 8.5, H - 3.0))
    if left:
        sys.exit(f"groups that do not fit: {left}")
    g.save()


main()
