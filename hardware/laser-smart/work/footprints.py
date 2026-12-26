"""Footprints that the KiCad library does not have, drawn from the "recommended layout" of the manufacturers.

Two others are copies of the KiCad library with one change, explained beside each.

Only parts whose datasheet was read are here.  A footprint must never come from a guess or from a similar part: the
error shows only when the board is made.
"""
import os
import re

# Name: (description, total length of the pads, gap between them, pad height, body length, body width), in mm.
# Lengths are along the current.  The copper is the one of the datasheet, the body its largest size.
COILS = {
    "L_Bourns_SRP1265A": ("Shielded power inductor, https://www.bourns.com/docs/Product-Datasheets/SRP1265A.pdf",
                          14.2, 8.0, 5.0, 14.0, 12.8),
    "L_Bourns_SRP4020TA": ("Shielded power inductor, https://www.bourns.com/docs/Product-Datasheets/SRP4020TA.pdf",
                           5.2, 2.2, 2.4, 4.7, 4.31),
}
# Relays of the Crydom CN series (DC output), seen from above with the marked face at the bottom.  Pin 1 is the origin.
# Number: (x, hole, copper), in mm, from the "recommended PCB hole layout".  The datasheet gives names, not numbers:
# 1 is A2-, 2 is A1+, 3 is 13(+) and 4 is 14.  The original board has the same order and the same distances.
RELAY = "Relay_SSR_Crydom_CN"
RELAY_PADS = {1: (0, 0.8, 1.47), 2: (-3.8, 0.8, 1.47), 3: (-20.2, 1.6, 2.3), 4: (-25.2, 1.6, 2.3)}
# Left, top, right, bottom of the body: the pins are not in its middle, so a centred outline would be wrong.
RELAY_BODY = (-27.1, -3.6, 0.9, 1.4)
# Tolerance of the relay body, more than the one of the coils.
RELAY_TOLERANCE = 0.5
# Free space around the part, for the placing machine.
COURTYARD = 0.25
# Copies of the KiCad library with one change: name there, name here.
LIBRARIES = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints"
HEAT_SINK_SOURCE, HEAT_SINK = "Heatsink_Fischer_SK104-STC-STIC_35x13mm_2xDrill2.5mm", "Heatsink_SK104_TO220"
BOOST_SOURCE = "Texas_HTSSOP-14-1EP_4.4x5mm_P0.65mm_EP3.4x5mm_Mask3.155x3.255mm_ThermalVias"
BOOST = "Texas_HTSSOP-14_Vias0.3mm"


def _line(x0, y0, x1, y1, layer, width):
    """One drawn segment."""
    return (f'\t(fp_line (start {x0:g} {y0:g}) (end {x1:g} {y1:g}) (stroke (width {width}) (type solid)) '
            f'(layer "{layer}"))')


def _box(x, y, layer, width):
    """Rectangle centred on the part, from its half sizes."""
    return (f'\t(fp_rect (start {-x:g} {-y:g}) (end {x:g} {y:g}) (stroke (width {width}) (type solid)) (fill no) '
            f'(layer "{layer}"))')


def coil_text(name):
    """Text of the `.kicad_mod` file of one coil of COILS."""
    description, length, gap, height, body_x, body_y = COILS[name]
    pad = round((length - gap) / 2, 3)
    centre = round((length + gap) / 4, 3)
    edge_x = round(max(length, body_x) / 2 + COURTYARD, 2)
    edge_y = round(body_y / 2 + COURTYARD, 2)
    font = "(effects (font (size 1 1) (thickness 0.15)))"
    out = [f'(footprint "{name}" (version 20260206) (generator "laser_smart_build") (layer "F.Cu")',
           f'\t(descr "{description}")', "\t(attr smd)",
           f'\t(property "Reference" "REF**" (at 0 {-edge_y - 1:g} 0) (layer "F.SilkS") {font})',
           f'\t(property "Value" "{name}" (at 0 {edge_y + 1:g} 0) (layer "F.Fab") {font})',
           _box(body_x / 2, body_y / 2, "F.Fab", 0.1), _box(edge_x, edge_y, "F.CrtYd", 0.05)]
    # The silkscreen only follows the two sides without pads: ink on a pad would spoil the solder joint.
    side = round(body_y / 2 + 0.11, 2)
    out += [_line(-body_x / 2, y, body_x / 2, y, "F.SilkS", 0.12) for y in (-side, side)]
    out += [f'\t(pad "{number}" smd roundrect (at {x:g} 0) (size {pad:g} {height:g}) (layers "F.Cu" "F.Mask" "F.Paste") '
            f'(roundrect_rratio {min(0.25, round(0.25 / pad, 4)):g}))' for number, x in ((1, -centre), (2, centre))]
    return "\n".join([*out, "\t(embedded_fonts no)", ")", ""])


def relay_text():
    """Text of the `.kicad_mod` file of the solid state relays."""
    left, top, right, bottom = RELAY_BODY
    middle = (left + right) / 2
    font = "(effects (font (size 1 1) (thickness 0.15)))"
    out = [f'(footprint "{RELAY}" (version 20260206) (generator "laser_smart_build") (layer "F.Cu")',
           '\t(descr "Solid state relay, Crydom CN series, DC output: 1 A2-, 2 A1+, 3 13(+), 4 14")',
           "\t(attr through_hole)",
           f'\t(property "Reference" "REF**" (at {middle:g} {top - 1.5:g} 0) (layer "F.SilkS") {font})',
           f'\t(property "Value" "{RELAY}" (at {middle:g} {bottom + 1.8:g} 0) (layer "F.Fab") {font})']
    for layer, width, gap in (("F.Fab", 0.1, 0), ("F.SilkS", 0.12, 0.11),
                              ("F.CrtYd", 0.05, RELAY_TOLERANCE + COURTYARD)):
        out.append(f'\t(fp_rect (start {left - gap:g} {top - gap:g}) (end {right + gap:g} {bottom + gap:g}) '
                   f'(stroke (width {width}) (type solid)) (fill no) (layer "{layer}"))')
    # A square pad 1, as in the datasheet: a relay soldered the wrong way round has its load on its control input.
    out += [f'\t(pad "{number}" thru_hole {"rect" if number == 1 else "circle"} (at {x:g} 0) (size {size:g} {size:g}) '
            f'(drill {hole:g}) (layers "*.Cu" "*.Mask"))' for number, (x, hole, size) in RELAY_PADS.items()]
    return "\n".join([*out, "\t(embedded_fonts no)", ")", ""])


def _kicad(library, name):
    """Text of a footprint of the KiCad library."""
    with open(os.path.join(LIBRARIES, f"{library}.pretty", f"{name}.kicad_mod"), encoding="utf-8") as file:
        return file.read()


def heat_sink_text():
    """Heat sink of the KiCad library with a courtyard open on the pocket of the transistor.

    The transistor stands inside the profile: with the rectangle of the library, every check would report the pair.
    """
    text = _kicad("Heatsink", HEAT_SINK_SOURCE)
    text, count = re.subn(r'\t\(fp_line(?:(?!\n\t\)).)*?\(layer "F\.CrtYd"\).*?\n\t\)\n', "", text, flags=re.DOTALL)
    if count != 4:
        raise RuntimeError("the heat sink of the KiCad library has changed: check its courtyard")
    # The back of the pocket is drawn by the transistor too: twice the same line is a smear on the board.
    text, count = re.subn(r'\t\(fp_line\n\t\t\(start 0 0\.85\)(?:(?!\n\t\)).)*?\(layer "F\.SilkS"\).*?\n\t\)\n', "", text,
                          flags=re.DOTALL)
    if count != 2:
        raise RuntimeError("the heat sink of the KiCad library has changed: check its drawing")
    # 17.8 x 6.8: half of the profile and 0.25 mm of margin.  5.6: half of the pocket for a TO-220 of 10.6 mm.
    frame = [(-17.8, -6.8), (17.8, -6.8), (17.8, 6.8), (5.6, 6.8), (5.6, 0.5), (-5.6, 0.5), (-5.6, 6.8), (-17.8, 6.8)]
    corners = " ".join(f"(xy {x} {y})" for x, y in frame)
    text = text.replace(f'"{HEAT_SINK_SOURCE}"', f'"{HEAT_SINK}"', 1).rstrip()
    return (text[:-1] + f'\t(fp_poly (pts {corners}) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))\n)\n')


def boost_text():
    """Case of the TPS55340 with heat vias of 0.3 mm: the 0.2 mm of the KiCad library is an extra cost at the factory."""
    text = _kicad("Package_SO", BOOST_SOURCE).replace(f'"{BOOST_SOURCE}"', f'"{BOOST}"', 1)
    small = "(size 0.5 0.5)\n\t\t(drill 0.2)"
    if small not in text:
        raise RuntimeError("the case of the TPS55340 has changed in the KiCad library: check its vias")
    return text.replace(small, "(size 0.6 0.6)\n\t\t(drill 0.3)")


def all_texts():
    """Every footprint of the project library: file text by name."""
    return {**{name: coil_text(name) for name in COILS}, RELAY: relay_text(),
            HEAT_SINK: heat_sink_text(), BOOST: boost_text()}
