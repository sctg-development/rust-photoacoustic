"""Distances that JLCPCB measures and that KiCad does not: between copper of the same net, and between ink and pads.

    python3 maker_check.py <board.kicad_pcb>      (with the Python of KiCad)

The rules check of KiCad ignores two items of one net, because a contact between them is no short circuit.  The factory
refuses them all the same: a thin strip of solder mask breaks, and the solder of a pad flows into the via beside it.
"""
import math
import sys

import pcbnew

# The factory reports an error under 0.102 mm of copper and 0.127 mm of ink.  A little more here: a board exactly at the
# limit passes or fails with the rounding of the files.
COPPER = 0.105
INK = 0.13
# Vias placed on purpose inside the large thermal pads (route_prepare.py), the only pads where they are allowed.
THERMAL = ("U301.57", "U23.")


def name(pad):
    """Reference and number of a pad, as on the drawing."""
    return f"{pad.GetParentFootprint().GetReference()}.{pad.GetNumber()}"


def place(position):
    """Position in the file, in millimetres, to find the fault in KiCad."""
    return f"({pcbnew.ToMM(position.x):.2f}, {pcbnew.ToMM(position.y):.2f})"


def close_vias(vias):
    """Pairs of vias whose copper rings are too near, whatever their nets."""
    faults = []
    ordered = sorted(vias, key=lambda via: via.GetPosition().x)
    for i, one in enumerate(ordered):
        for other in ordered[i + 1:]:
            # Sorted from left to right: the first one that is too far on the right ends the search.
            if pcbnew.ToMM(other.GetPosition().x - one.GetPosition().x) > 1.0:
                break
            gap = math.dist(one.GetPosition(), other.GetPosition()) - (one.GetWidth(pcbnew.F_Cu) + other.GetWidth(pcbnew.F_Cu)) / 2
            if pcbnew.ToMM(gap) < COPPER:
                faults.append(f"two vias of {one.GetNetname()} at {pcbnew.ToMM(gap):.3f} mm {place(one.GetPosition())}")
    return faults


def vias_beside_pads(vias, pads):
    """Vias that touch a pad of their own net, or nearly."""
    faults = []
    for pad in pads:
        if name(pad).startswith(THERMAL):
            continue
        # The two outer layers: a pad can have another shape, or none, on the back.
        for layer in (pcbnew.F_Cu, pcbnew.B_Cu):
            if not pad.IsOnLayer(layer):
                continue
            shape = pad.GetEffectiveShape(layer)
            faults += [f"via of {via.GetNetname()} beside {name(pad)} {place(via.GetPosition())}" for via in vias
                       if shape.Collide(via.GetPosition(), via.GetWidth(layer) // 2 + pcbnew.FromMM(COPPER))]
    return faults


def ink_near_pads(board):
    """Lines of the silkscreen that run too near a solder pad of their own part."""
    faults = []
    for footprint in board.GetFootprints():
        for item in footprint.GraphicalItems():
            if item.GetClass() != "PCB_SHAPE" or item.GetLayer() not in (pcbnew.F_SilkS, pcbnew.B_SilkS):
                continue
            front = item.GetLayer() == pcbnew.F_SilkS
            copper, opening = (pcbnew.F_Cu, pcbnew.F_Mask) if front else (pcbnew.B_Cu, pcbnew.B_Mask)
            # Copper under the solder mask is not soldered: ink over it is harmless (thermal pad of U401).
            faults += [f"ink of {name(pad)} {place(pad.GetPosition())}" for pad in footprint.Pads()
                       if pad.IsOnLayer(copper) and pad.IsOnLayer(opening)
                       and item.GetEffectiveShape().Collide(pad.GetEffectiveShape(copper), pcbnew.FromMM(INK))]
    return faults


def main():
    """Prints the faults; returns True when there is none."""
    board = pcbnew.LoadBoard(sys.argv[1])
    vias = [track for track in board.GetTracks() if track.GetClass() == "PCB_VIA"]
    pads = [pad for footprint in board.GetFootprints() for pad in footprint.Pads() if pad.GetNetname()]
    # Two outer layers can report the same pad twice: once is enough.
    faults = sorted(set(close_vias(vias) + vias_beside_pads(vias, pads) + ink_near_pads(board)))
    print(f"  rules of the maker: {len(vias)} vias, {len(faults)} faults")
    for fault in faults:
        print("    " + fault)
    return not faults


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
