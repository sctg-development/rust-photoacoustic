"""Reads the report of the rules check of KiCad: prints the faults by kind, and fails on the first one that is not accepted.

    python3 read_drc.py <drc.json>
"""
import collections
import json
import sys

# (kind of fault, part): why it is accepted.  Nothing else passes, warnings included.
ACCEPTED = {
    ("silk_edge_clearance", "J302"): "the USB socket passes over the edge, as its maker asks, and its drawing with it",
    ("lib_footprint_mismatch", "SW301"): "lines of the silkscreen shortened by route_finish.py, for JLCPCB",
    ("lib_footprint_mismatch", "SW302"): "the same",
}


def accepted(fault):
    """True for a fault of the list above: the kind and the part must both be the ones that were examined."""
    return any(fault["type"] == kind and any(part in item["description"].split() for item in fault["items"])
               for kind, part in ACCEPTED)


def main():
    """Returns True when the board has no open connection and no fault."""
    with open(sys.argv[1], encoding="utf-8") as file:
        # The three lists are separate in the report; a board is good only when the three are empty.
        report = json.load(file)
    faults = report["violations"] + report["unconnected_items"] + report["schematic_parity"]
    # The accepted ones are counted on the first line: they must stay visible, and their number must not grow.
    known = [fault for fault in faults if accepted(fault)]
    faults = [fault for fault in faults if not accepted(fault)]
    count, shown = collections.Counter(fault["type"] for fault in faults), collections.Counter()
    print(f"  DRC: {len(report['unconnected_items'])} open connections, {len(report['violations'])} violations, "
          f"{len(report['schematic_parity'])} differences with the schematic, {len(known)} accepted")
    for fault in faults:
        # Five of each kind are enough to find the cause, and 200 lines would hide the other kinds.
        shown[fault["type"]] += 1
        if shown[fault["type"]] <= 5:
            place = fault["items"][0].get("pos", {}) if fault["items"] else {}
            print(f"    {fault['type']} ({count[fault['type']]}): " + " / ".join(i["description"] for i in fault["items"])[:200],
                  f"({place.get('x', 0):.2f}, {place.get('y', 0):.2f})")
    return not faults


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
