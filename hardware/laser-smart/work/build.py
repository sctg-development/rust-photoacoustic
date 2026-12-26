"""Builds the KiCad project of the Laser+Smart board from sheets.py and exports what is needed to check it.

    python3 build.py

Outputs in ../kicad: project, sheets, symbol library, net list (for ../parity) and a PDF.  The KiCad files are
generated: edit the scripts, not the files.  The build fails when a pin is forgotten or when two nets would touch.
"""
import json
import os
import re
import subprocess
import sys

import board_rules
import footprints
import sheet_boost
import sheet_cell
import sheet_converters
import sheet_key
import sheet_microphones
import sheet_pi
import sheet_power
import sheet_processor
import sheet_tec
import sheets
import symlib
from schematic import PROJECT, Sheet, reset_uid, uid
from sexp import dump

# The project is written beside the scripts, wherever the repository was cloned.
KICAD = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "kicad")
FOOTPRINTS = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints"
KICAD_CLI = os.environ.get("KICAD_CLI", "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli")
TITLE = "Laser+Smart - digital laser / TEC driver"
# Printed by the worksheet.  The drawing number is not given yet.
TITLE_BLOCK = (f'\t(title_block (title "{TITLE}") (date "2026-12-22") (rev "A (draft)") (company "SCTG Development")\n'
               '\t\t(comment 1 "to be assigned") (comment 2 "draft - not for manufacturing"))')

# File, name shown on the sheet, page number, parts, layout.
# File, title, page, function that lists the parts, function that draws.  Page 1 is the index made by this script.
# Do not renumber the pages: the checks made by hand on a printed drawing refer to them.
SHEETS = [("current_source.kicad_sch", "Laser current source", 2, sheets.current_source_parts, sheets.current_source),
          ("laser_supply.kicad_sch", "Laser supply", 3, sheets.laser_supply_parts, sheets.laser_supply),
          ("tec.kicad_sch", "Laser temperature (TEC)", 4, sheet_tec.tec_parts, sheet_tec.tec),
          ("laser_boost.kicad_sch", "Laser supply converter", 5, sheet_boost.boost_parts, sheet_boost.boost),
          ("power.kicad_sch", "Power input and laser connector", 6, sheet_power.power_parts, sheet_power.power),
          ("laser_key.kicad_sch", "Laser key and hardware limits", 7, sheet_key.key_parts, sheet_key.key),
          ("processor.kicad_sch", "Processor and USB", 8, sheet_processor.processor_parts, sheet_processor.processor),
          ("converters.kicad_sch", "Measurements, modulation and commands", 9, sheet_converters.converter_parts,
           sheet_converters.converters),
          ("raspberry_pi.kicad_sch", "Raspberry Pi and its supply", 10, sheet_pi.pi_parts, sheet_pi.raspberry),
          ("gas_cell.kicad_sch", "Gas cell temperature", 11, sheet_cell.cell_parts, sheet_cell.cell),
          ("microphones.kicad_sch", "Microphones", 12, sheet_microphones.microphone_parts, sheet_microphones.microphones)]


def write(name, text):
    """Writes one file of the project."""
    with open(os.path.join(KICAD, name), "w", encoding="utf-8") as file:
        file.write(text)


def root(root_uuid, uuids):
    """Text of the root sheet: one box per functional sheet.

    The boxes have no pins: the sheets are joined by global labels only, as on the original drawing, so that a net has
    one single name everywhere.
    """
    out = [f'(kicad_sch (version 20260306) (generator "laser_smart_build") (generator_version "1.0") '
           f'(uuid "{root_uuid}") (paper "A3")', TITLE_BLOCK, "\t(lib_symbols)"]
    for i, ((file, name, page, *_), sheet_uuid) in enumerate(zip(SHEETS, uuids)):
        # Four boxes in a row: with three, the last pages fell under the bottom of the sheet.
        x, y = 20 + (i % 4) * 98, 50 + (i // 4) * 70
        out.append(f'\t(sheet (at {x} {y}) (size 90 50) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) '
                   f'(stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0)) (uuid "{sheet_uuid}")\n'
                   f'\t\t(property "Sheetname" "{name}" (at {x} {y - 1} 0) '
                   f'(effects (font (size 1.8 1.8)) (justify left bottom)))\n'
                   f'\t\t(property "Sheetfile" "{file}" (at {x} {y + 51} 0) '
                   f'(effects (font (size 1.27 1.27)) (justify left top)))\n'
                   f'\t\t(instances (project "{PROJECT}" (path "/{root_uuid}" (page "{page}")))))')
    out.append('\t(sheet_instances (path "/" (page "1")))\n\t(embedded_fonts no)\n)\n')
    return "\n".join(out)


def build():
    """Writes the project and returns the list of drawing errors.

    The files are written even when there are errors: the drawing is the easiest way to see where they are.
    """
    # The counter is reset and the sheets are named first, so that two builds give the same files.
    reset_uid()
    symbols = symlib.all_symbols()
    texts = {name: dump(node) for name, node in symbols.items()}
    shapes = {name: symlib.geometry(node) for name, node in symbols.items()}
    root_uuid = uid()
    uuids = [uid() for _ in SHEETS]
    errors = []
    owners = {}
    for (file, name, page, parts, layout), sheet_uuid in zip(SHEETS, uuids):
        contents = parts()
        # KiCad accepts the same reference on two pages without a word here, then mixes both parts on the board.
        errors += [f"{file}: {ref} is already used in {owners[ref]}" for ref in contents if ref in owners]
        owners.update(dict.fromkeys(contents, file))
        sheet = Sheet(contents, shapes, texts, name, file, page, sheet_uuid, root_uuid)
        layout(sheet)
        errors += [f"{file}: {error}" for error in sheet.build()]
        # A part in the list and not on the drawing would be bought and never connected.
        placed = {ref for ref, _ in sheet.units}
        errors += [f"{file}: {ref} is not placed" for ref in sorted(set(contents) - placed)]
        write(file, sheet.text(TITLE_BLOCK))
    write(f"{PROJECT}.kicad_sch", root(root_uuid, uuids))
    write(f"{PROJECT}.kicad_sym", symlib.library_text())
    # KiCad reads the title block from the board section for the PCB and from the other one for the schematic.
    worksheet = {"page_layout_descr_file": f"{PROJECT}.kicad_wks"}
    write(f"{PROJECT}.kicad_pro", json.dumps({
        "board": {"design_settings": board_rules.design_settings(), **worksheet},
        "meta": {"filename": f"{PROJECT}.kicad_pro", "version": 3}, "net_settings": board_rules.net_settings(),
        "schematic": {**worksheet, "meta": {"version": 1}}, "sheets": [],
        "text_variables": {"AUTHOR": "SCTG Development"}}, indent=2) + "\n")
    write("sym-lib-table", f'(sym_lib_table (version 7)\n  (lib (name "{PROJECT}")(type "KiCad")'
          f'(uri "${{KIPRJMOD}}/{PROJECT}.kicad_sym")(options "")(descr "Project symbols"))\n)\n')
    os.makedirs(os.path.join(KICAD, f"{PROJECT}.pretty"), exist_ok=True)
    for name, text in footprints.all_texts().items():
        write(os.path.join(f"{PROJECT}.pretty", f"{name}.kicad_mod"), text)
    write("fp-lib-table", f'(fp_lib_table (version 7)\n  (lib (name "{PROJECT}")(type "KiCad")'
          f'(uri "${{KIPRJMOD}}/{PROJECT}.pretty")(options "")(descr "Project footprints"))\n)\n')
    return errors


def export():
    """Writes the net list, the PDF and the ERC report with KiCad itself, so the drawn wires are what is checked."""
    source = os.path.join(KICAD, f"{PROJECT}.kicad_sch")
    running = []
    for command, output in ((["netlist", "--format", "kicadsexpr"], f"{PROJECT}.net"), (["pdf"], f"{PROJECT}.pdf"),
                            (["erc", "--format", "json", "--severity-all"], "erc.json")):
        # The electrical check is a command of its own, the two others are exports.
        verb = ["sch", "erc"] if command[0] == "erc" else ["sch", "export", command[0]]
        running.append(subprocess.Popen([KICAD_CLI, *verb, *command[1:], "-o", os.path.join(KICAD, output), source],
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    # The three only read the drawing and write different files: together they take the time of the slowest one.
    if any([process.wait() for process in running]):
        raise RuntimeError("KiCad could not export the drawing")
    # KiCad writes the full path of the project and the time in the net list: the path is private, and both would change
    # the file at each build.
    netlist = f"{PROJECT}.net"
    with open(os.path.join(KICAD, netlist), encoding="utf-8") as file:
        text = file.read()
    # One replacement only: the same words may appear further in the text of a part.
    text = re.sub(r'\(source "[^"]*"\)', f'(source "{PROJECT}.kicad_sch")', text, count=1)
    write(netlist, re.sub(r'\(date "[^"]*"\)', '(date "")', text, count=1))


def footprint_faults():
    """Compares the pins of each symbol with the pads of its footprint, by number, and returns the faults as sentences.

    A thermal pad without a pin, or a pin without a pad, is not seen by the ERC and would only show on the board.  Equal
    numbers do not prove that the functions are the same: that needs the datasheet.
    """
    # Only the numbers are compared: KiCad joins a pin and a pad by their number, never by their name.
    pins = {name: set(re.findall(r'\(number "([^"]+)"', dump(node))) for name, node in symlib.all_symbols().items()}
    faults = []
    for _, _, _, parts, _ in SHEETS:
        for ref, part in parts().items():
            if not part.footprint:
                faults.append(f"{ref} has no footprint")
                continue
            library, name = part.footprint.split(":")
            # The few footprints drawn by footprints.py are in the project, all the others come with KiCad.
            folder = KICAD if library == PROJECT else FOOTPRINTS
            path = os.path.join(folder, f"{library}.pretty", f"{name}.kicad_mod")
            if not os.path.exists(path):
                faults.append(f"{ref}: unknown footprint {part.footprint}")
                continue
            with open(path, encoding="utf-8") as file:
                # Pads without a number only hold the part or carry solder paste.
                pads = set(re.findall(r'\(pad "([^"]+)"', file.read()))
            if pins[part.sym] != pads:
                faults.append(f"{ref}: pins and pads differ: {', '.join(sorted(pins[part.sym] ^ pads))}")
    return faults


def wiring_faults():
    """Returns the faults that KiCad found in its own reading of the drawing, as sentences.

    The checks of `build` trust our own idea of what is connected; KiCad decides in the end.  Example: a pin in the
    middle of a wire looks connected on the paper, and KiCad ignores it.
    """
    with open(os.path.join(KICAD, "erc.json"), encoding="utf-8") as file:
        # One entry for each sheet, even without fault.
        report = json.load(file)
    # Only this one is accepted: KiCad does not know that a fuse or a coil lets the supply through.
    return [f"{sheet['path']} {fault['type']}: " + ", ".join(item["description"] for item in fault["items"])
            for sheet in report["sheets"] for fault in sheet["violations"] if fault["type"] != "power_pin_not_driven"]


if __name__ == "__main__":
    # The export comes before the two checks: they read what KiCad understood, not what we meant.
    problems = build()
    export()
    problems += wiring_faults() + footprint_faults()
    print("\n".join(problems) or "drawing complete")
    sys.exit(1 if problems else 0)
