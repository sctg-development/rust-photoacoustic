"""Reads the manufacturing sources of the original driver board.

The original files are private: they stay outside this repository and their folder is given on the
command line. Nothing read here may be copied into a committed file.

Two sources are read here, both written by the original CAD tool (Proteus 8):

* the project file (`*.pdsprj`, a zip): its layout member gives, for each pad, the position and the
  net. The format is not documented; it was worked out on this board, so every assumption is
  checked while reading and an unexpected byte is an error, never a guess;
* the bill of materials (`*.xlsx`).
"""

import re
import struct
import xml.etree.ElementTree as ElementTree
import zipfile
from dataclasses import dataclass, field

# The layout stores positions in units of 10 nm.
UNITS_PER_MM = 100_000
# First four bytes of a pad record: the copper layers of the pad (bottom, all layers, or top).
PAD_LAYERS = {b"\x0f\0\0\0": "bottom", b"\xff\xff\0\x80": "through", b"\0\0\0\0": "top"}
# No part of this board has more pads; a larger number means that the reader lost its place.
MAX_PADS = 60


class FormatError(Exception):
    """The file does not look like the one this reader was written for."""


@dataclass
class Pad:
    """One pad: its number (1-based, in package order), net (None if unconnected) and place in mm."""

    number: int
    net: str | None
    x: float
    y: float
    layer: str


@dataclass
class Part:
    """One part of the original board."""

    ref: str
    package: str
    value: str
    pads: list[Pad] = field(default_factory=list)


def _net_name(raw):
    """Cleans a net name: `=POWER` only marks power nets, `{NC}` marks a pin left open."""
    name = raw.replace("=POWER", "")
    return None if name == "{NC}" else name


def _string(data, at):
    """Reads a string stored as one length byte followed by the characters."""
    size = data[at]
    return data[at + 1:at + 1 + size].decode("latin1"), at + 1 + size


def _pads(data, at, ref):
    """Reads the pad table that ends a part record."""
    (count,) = struct.unpack_from("<I", data, at)
    if not 0 < count <= MAX_PADS:
        raise FormatError(f"{ref}: {count} pads")
    at += 4
    pads = []
    for number in range(1, count + 1):
        layer = PAD_LAYERS.get(data[at:at + 4])
        if layer is None:
            raise FormatError(f"{ref}: unknown pad layers {data[at:at + 4].hex()}")
        x, y = struct.unpack_from("<ii", data, at + 7)
        # 28 fixed bytes, then the list of net names (0 or 1 on this board).
        (names,) = struct.unpack_from("<I", data, at + 28)
        if names > 1:
            raise FormatError(f"{ref}: pad {number} has {names} nets")
        at += 32
        net = None
        if names:
            raw, at = _string(data, at)
            net = _net_name(raw)
        pads.append(Pad(number, net, x / UNITS_PER_MM, y / UNITS_PER_MM, layer))
    return pads


def read_layout(data):
    """Returns the parts of a Proteus layout (`ROOT.LYT`), by reference.

    Each part record is found by its two fixed labels, "PART REFERENCE" and "PART VALUE": the text
    before a label is the reference (or the value), and the pads follow the second one.
    """
    parts = {}
    for label in re.finditer(rb"PART REFERENCE\0", data):
        head = data[max(0, label.start() - 90):label.start()]
        # The reference is the last length-prefixed name before the label. A byte that follows it
        # may look like a letter, so the length byte decides where it ends.
        found = [m for m in re.finditer(rb"\xff([\x02-\x06])([A-Z]{1,3}\d{1,3})", head)
                 if len(m[2]) >= m[1][0]]
        end = data.find(b"PART VALUE\0", label.end(), label.end() + 200)
        if not found or end < 0:
            continue  # a library package, not a part of the board
        ref = found[-1][2][:found[-1][1][0]].decode()
        package = re.search(rb"([\x02-\x20])([ -~]{2,32})$", head[:found[-1].start()])
        # The value is stored like the reference: after a 0xff byte, shortly after the label.
        mark = data.index(b"\xff", label.end())
        value, _ = _string(data, mark + 1)
        if ref in parts:
            raise FormatError(f"{ref} is there twice")
        parts[ref] = Part(ref, package[2].decode("latin1") if package else "", value,
                          _pads(data, end + len(b"PART VALUE\0") + 4, ref))
    if not parts:
        raise FormatError("no part found")
    return parts


def read_project(path):
    """Returns the parts of a Proteus project file."""
    with zipfile.ZipFile(path) as project:
        return read_layout(project.read("ROOT.LYT"))


# ------------------------------------------------------------------------- bill of materials

_SHEET = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"


def expand_refs(text):
    """Expands a reference cell: `R2-R3, R8` gives R2, R3, R8.

    The cells contain invisible characters (soft hyphens, zero-width spaces) that come from the
    page layout of the spreadsheet; they are removed first. Words that are not references, such as
    a section title, are ignored.
    """
    text = re.sub(r"[\u200b\u00ad\s]", "", text)
    refs = []
    for item in text.split(","):
        span = re.fullmatch(r"([A-Z]+)(\d+)-\1(\d+)", item)
        if span:
            refs += [f"{span[1]}{n}" for n in range(int(span[2]), int(span[3]) + 1)]
        elif re.fullmatch(r"[A-Z]+\d+", item):
            refs.append(item)
    return refs


def read_bom(path):
    """Returns `{ref: [(value, manufacturer part number), ...]}` from the original spreadsheet.

    A reference can have several lines: the variants of the board (laser, cell heater) share one
    file. They are all returned, because choosing one is a decision for the reader of the report.
    """
    with zipfile.ZipFile(path) as book:
        strings = ["".join(t.text or "" for t in item.iter(_SHEET + "t"))
                   for item in ElementTree.fromstring(book.read("xl/sharedStrings.xml"))]
        sheet = ElementTree.fromstring(book.read("xl/worksheets/sheet1.xml"))
    bom = {}
    for row in sheet.iter(_SHEET + "row"):
        cells = {}
        for cell in row:
            value = cell.find(_SHEET + "v")
            if value is not None:
                # Type "s" is an index in the table of shared strings, anything else is the value.
                text = strings[int(value.text)] if cell.get("t") == "s" else value.text
                cells[re.match("[A-Z]+", cell.get("r"))[0]] = (text or "").strip()
        # Columns of this spreadsheet: D references, F designation, G value, L part number.
        for ref in expand_refs(cells.get("D", "")):
            bom.setdefault(ref, []).append((cells.get("G") or cells.get("F", ""), cells.get("L", "")))
    return bom
