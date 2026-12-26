"""Keeps the places of the small parts chosen by the placement program, in placement_auto.json.

    python3 keep_placement.py <placed board.kicad_pcb>      (with the Python of KiCad)

The file is the memory of this choice: place_board.py reads it, so the board can be built again without the program, which
takes minutes and would choose otherwise after a change of version.
"""
import json
import sys

import pcbnew

from place_board import AUTO, ORIGIN

if __name__ == "__main__":
    places = {}
    for footprint in pcbnew.LoadBoard(sys.argv[1]).GetFootprints():
        # The locked parts have their place in placement.py, with a reason: only one source for each part.
        if not footprint.IsLocked():
            position = footprint.GetPosition()
            places[footprint.GetReference()] = [round(pcbnew.ToMM(position.x) - ORIGIN[0], 3),
                                                round(pcbnew.ToMM(position.y) - ORIGIN[1], 3),
                                                round(footprint.GetOrientationDegrees(), 1)]
    with open(AUTO, "w", encoding="utf-8") as file:
        # One part per line: a part that moves shows as one line in git.
        file.write("{\n" + ",\n".join(f'"{ref}": {json.dumps(places[ref])}' for ref in sorted(places)) + "\n}\n")
    print(len(places), "parts kept")
