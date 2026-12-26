"""Design rules of the Laser+Smart board: what KiCad and the router must respect.

They are the standard capabilities of the manufacturers, not their limits: a finer rule costs more and gives more rejects.
Written in the project by build.py, because KiCad keeps its rules in the project file and not in the board.
"""

# Sizes in millimetres.  0.15: the pins of the processor are 0.4 mm apart and leave only 0.2 mm between their pads.
CLEARANCE = 0.15
TRACK = 0.2
VIA, VIA_HOLE = 0.6, 0.3
EDGE = 0.5

# class -> (width of the tracks, nets).  Outer copper of 35 um: 1 mm carries 2.4 A for 10 degrees of heating (IPC-2221).
# These widths are for the branches only: every current above 1 A has areas of copper, drawn by route_prepare.py.
CLASSES = {
    # Nets with a large current: their branches go to capacitors, drivers and measures.
    "Power": (0.5, ["+12V", "12V_FUSED", "+12V_PUIS_TEC1", "+5V_PI", "TEC+", "TEC-", "Net-(J7-Pin_3)", "Net-(Q213-S)",
                    "Net-(D2-K)", "Net-(Q71-D)", "Net-(Q81-D)", "Net-(Q72-S)", "Net-(C17-Pad1)", "Net-(D401-K)",
                    "Net-(U401-VIN)", "Net-(D431-?)", "Net-(D432-A)", "Net-(F431-Pad2)", "Net-(J431-*)",
                    "Net-(D211-?)"]),
    # Supplies of the circuits, 0.5 A at most.
    "Supply": (0.4, ["VCC", "+3V3", "+3V3A", "VREF_LAS", "VREF1", "Net-(U303-VBUS)", "Net-(D2-A)", "+15V_LASER",
                     "Net-(L4-Pad1)", "ALIM_AOP_LASER"]),
}


def design_settings():
    """Returns the content of `board.design_settings` of the project file."""
    return {
        "rules": {
            "min_clearance": CLEARANCE, "min_track_width": 0.15, "min_via_diameter": VIA, "min_via_annular_width": 0.15,
            "min_through_hole_diameter": VIA_HOLE, "min_hole_to_hole": 0.25, "min_hole_clearance": 0.25,
            "min_copper_edge_clearance": EDGE, "min_silk_clearance": 0.0, "min_text_height": 0.8,
            "min_text_thickness": 0.12, "min_resolved_spokes": 1, "max_error": 0.005,
            "solder_mask_to_copper_clearance": 0.0, "use_height_for_length_calcs": True},
        "track_widths": [0.0, TRACK, 0.4, 0.8, 1.0, 2.0],
        "via_dimensions": [{"diameter": 0.0, "drill": 0.0}, {"diameter": VIA, "drill": VIA_HOLE}],
        "defaults": {"silk_line_width": 0.15, "silk_text_size_h": 1.0, "silk_text_size_v": 1.0,
                     "silk_text_thickness": 0.15, "zones": {"min_clearance": 0.2}},
        "meta": {"version": 2}, "zones_allow_external_fillets": False}


def net_settings():
    """Returns the content of `net_settings` of the project file: the classes, and the nets of each one."""
    def one(name, width, rank):
        return {"name": name, "clearance": CLEARANCE, "track_width": width, "via_diameter": VIA, "via_drill": VIA_HOLE,
                "microvia_diameter": 0.3, "microvia_drill": 0.1, "diff_pair_width": 0.2, "diff_pair_gap": 0.2,
                "diff_pair_via_gap": 0.25, "wire_width": 6, "bus_width": 12, "line_style": 0, "priority": rank,
                "pcb_color": "rgba(0, 0, 0, 0.000)", "schematic_color": "rgba(0, 0, 0, 0.000)"}

    # The largest number is the last choice of KiCad: a net takes this class only when no pattern gives it another one.
    classes = [one("Default", TRACK, 2147483647)]
    patterns = []
    for rank, (name, (width, nets)) in enumerate(CLASSES.items()):
        classes.append(one(name, width, rank))
        # By pattern and not by assignment: KiCad writes the assignments again by itself, and the file would change at each opening.
        patterns += [{"netclass": name, "pattern": net} for net in nets]
    return {"classes": classes, "meta": {"version": 4}, "net_colors": None, "netclass_assignments": None,
            "netclass_patterns": patterns}
