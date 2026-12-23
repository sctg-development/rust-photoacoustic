"""Compares the net list of a new board with the one of the original board.

The comparison is exact. Each net is reduced to the set of the original part pins it connects; two
circuits are the same if and only if these sets are the same. Net names are not used, since a new
drawing is free to rename them, and parts added by the new board are ignored: only what they do to
the original parts counts.

The two pins of a resistor, a ceramic capacitor, an inductor or a fuse can be exchanged without
changing anything, so both are called `*`.
"""

import re
from collections import Counter, defaultdict
from dataclasses import dataclass, field

# Two-pin parts without polarity: reference prefix. Polarised capacitors are recognised by their
# package, because they share the prefix of the others.
UNPOLARISED = ("R", "C", "L", "FU")
POLARISED_PACKAGE = "ELEC"


@dataclass
class Rules:
    """Differences that are wanted, each with its reason (see `rules.toml`)."""

    only: set = field(default_factory=set)      # check these parts only (work in progress)
    pins: dict = field(default_factory=dict)    # {ref: {original pin: new pin}}
    dropped: dict = field(default_factory=dict)  # {ref: reason}
    moved: dict = field(default_factory=dict)   # {"ref.pin" (original pin): reason}
    values: dict = field(default_factory=dict)  # {ref: {"new": value, "reason": text}}
    # {ref: {original pin: "REF.pin REF.pin", "reason": text}}
    split: dict = field(default_factory=dict)

    @classmethod
    def load(cls, table):
        """Builds the rules from a parsed TOML file and refuses an entry without a reason."""
        unknown = set(table) - {"only", "pins", "dropped", "moved", "values", "split"}
        if unknown:
            raise ValueError(f"unknown section: {', '.join(sorted(unknown))}")
        rules = cls(set(table.get("only", {}).get("refs", [])), table.get("pins", {}),
                    table.get("dropped", {}), table.get("moved", {}), table.get("values", {}), table.get("split", {}))
        reasons = (list(rules.dropped.items()) + list(rules.moved.items())
                   + [(ref, rule.get("reason", "")) for section in (rules.values, rules.split) for ref, rule in section.items()])
        for name, reason in reasons:
            if not str(reason).strip():
                raise ValueError(f"{name}: a difference needs a reason")
        return rules


def read_kicad(text):
    """Reads a KiCad net list (`kicad-cli sch export netlist --format kicadsexpr`).

    Returns `({ref: value}, {ref: {pin: net}})`.
    """
    values = {m[1]: m[2] for m in
              re.finditer(r'\(comp\s+\(ref "([^"]+)"\)\s+\(value "([^"]*)"\)', text)}
    pins = defaultdict(dict)
    for block in re.split(r"\(net\s+\(code", text)[1:]:
        name = re.search(r'\(name "([^"]*)"\)', block)[1]
        for ref, pin in re.findall(r'\(node\s+\(ref "([^"]+)"\)\s+\(pin "([^"]+)"\)', block):
            pins[ref][pin] = name
    return values, dict(pins)


def _exchangeable(part):
    """Tells whether the two pins of an original part can be exchanged."""
    return (len(part.pads) == 2 and part.ref.rstrip("0123456789") in UNPOLARISED
            and not part.package.startswith(POLARISED_PACKAGE))


def _join_split(new_pins, rules):
    """Rebuilds each original part that several new parts replace, so that it is compared like the others.

    Dropping such a part would be simpler, but then nobody would check the wires of its successors.
    Returns `(new pins with the rebuilt parts, problems)`.
    """
    joined, problems = dict(new_pins), []
    for ref, rule in rules.split.items():
        if ref in new_pins:
            problems.append(f"{ref}: declared as split, but it is on the new board")
        joined[ref] = {}
        for pin, targets in rule.items():
            if pin == "reason":
                continue
            nets = {new_pins.get(new, {}).get(number) for new, number in
                    (target.split(".") for target in targets.split())}
            # An original pin that becomes two pins, such as a common drain, is right only if they are joined.
            if len(nets) != 1 or None in nets:
                problems.append(f"{ref}.{pin}: {targets} are missing or not joined together")
            else:
                joined[ref][pin] = nets.pop()
    return joined, problems


def compare_nets(parts, new_pins, rules):
    """Returns the list of connection differences, as sentences. An empty list means identical."""
    new_pins, problems = _join_split(new_pins, rules)
    refs = {r for r in parts if r not in rules.dropped and (not rules.only or r in rules.only)}
    for ref in sorted(rules.dropped):
        if ref in new_pins:
            problems.append(f"{ref}: declared as dropped, but it is on the new board")
    missing = sorted(refs - set(new_pins))
    problems += [f"{ref}: missing on the new board" for ref in missing]
    refs -= set(missing)

    old_nets, new_nets = defaultdict(Counter), defaultdict(Counter)
    used_moves = set()
    moved_refs = {name.partition(".")[0] for name in rules.moved}
    for ref in refs:
        # The pins of a part with a moved pin are not exchangeable: the other pin must still be checked.
        part, free = parts[ref], _exchangeable(parts[ref]) and ref not in moved_refs
        pin_map = {str(k): str(v) for k, v in rules.pins.get(ref, {}).items()}
        for pad in part.pads:
            old = str(pad.number)
            # A net with one pin only is an open pin for the board; KiCad gives it a name.
            if pad.net:
                old_nets[pad.net][(ref, "*" if free else old)] += 1
            new = pin_map.pop(old, old)
            if new not in new_pins[ref]:
                # A pad without a net only holds the part on the board: nothing is lost if the new one has none.
                if not pad.net:
                    continue
                problems.append(f"{ref}.{old}: the new part has no pin {new}")
            else:
                new_nets[new_pins[ref][new]][(ref, "*" if free else old)] += 1
        problems += [f"{ref}: the pin map names pin {pin}, which does not exist" for pin in pin_map]

    # Pins that are moved on purpose are taken out of both sides. The rest of their nets is still
    # compared, so a declared change cannot hide another one.
    for name in rules.moved:
        ref, _, pin = name.partition(".")
        for nets in (old_nets, new_nets):
            for pins in nets.values():
                if pins.pop((ref, pin), None):
                    used_moves.add(name)
    problems += [f"{name}: declared as moved, but there is no such pin"
                 for name in sorted(set(rules.moved) - used_moves)]

    def multi(nets):
        """Nets with at least two pins: a single pin connects nothing."""
        return {name: pins for name, pins in nets.items() if sum(pins.values()) > 1}

    old_nets, new_nets = multi(old_nets), multi(new_nets)
    same = {frozenset(p.items()) for p in old_nets.values()} & {
        frozenset(p.items()) for p in new_nets.values()}
    left_new = {n: p for n, p in new_nets.items() if frozenset(p.items()) not in same}
    explained = set()
    for name, pins in sorted(old_nets.items()):
        if frozenset(pins.items()) in same:
            continue
        # The closest new net makes the message readable; it has no influence on the verdict.
        best = max(left_new, key=lambda n: sum((left_new[n] & pins).values()), default=None)
        if best is None or not left_new[best] & pins:
            problems.append(f"net {name}: not found on the new board ({_text(pins)})")
            continue
        explained.add(best)
        lost, extra = pins - left_new[best], left_new[best] - pins
        problems.append(f"net {name} (new name {best}):"
                        + (f" lost {_text(lost)}" if lost else "")
                        + (" and" if lost and extra else "")
                        + (f" gained {_text(extra)}" if extra else ""))
    for name in sorted(set(left_new) - explained):
        problems.append(f"new net {name}: joins {_text(left_new[name])}, not connected originally")
    return problems


def _text(pins):
    """Writes a set of pins for a person."""
    return ", ".join(f"{ref}.{pin}" if pin != "*" else ref for ref, pin in sorted(pins))


# --------------------------------------------------------------------------------- part values

_FACTOR = {"p": 1e-12, "n": 1e-9, "u": 1e-6, "µ": 1e-6, "m": 1e-3, "r": 1.0, "k": 1e3, "M": 1e6}


def number(text):
    """Reads the value of a passive part: `5,6k`, `0R1 3W`, `4k7` and `100nF` are understood.

    Returns None when the text does not start with a number. `K` is accepted for kilo, but `M`
    and `m` are different, as everywhere.
    """
    text = text.strip().replace(",", ".").replace("K", "k").replace("R", "r")
    found = re.match(r"(\d*\.?\d+)\s*([pnuµmrkM]?)(\d*)", text)
    if not found:
        return None
    whole, unit, decimals = found.groups()
    # "4k7" and "0r1": the letter takes the place of the decimal point.
    if unit and decimals and "." not in whole:
        whole = f"{whole}.{decimals}"
    return float(whole) * _FACTOR.get(unit, 1.0)


def _same_value(a, b):
    """Compares two values: as numbers for passive parts, else as part numbers."""
    x, y = number(a), number(b)
    if x is not None and y is not None:
        return abs(x - y) <= 1e-6 * max(x, y)
    a, b = (re.sub(r"[^A-Z0-9]", "", t.upper()) for t in (a, b))
    # The bill of materials gives the full order code, the drawing only its beginning.
    return bool(a and b) and (a.startswith(b) or b.startswith(a))


def compare_values(parts, bom, new_values, rules):
    """Compares the values with the original drawing and the original bill of materials.

    Returns `(differences, notes)`. A note tells that the two original sources disagree with each
    other: nothing can be decided from the files, someone has to look at a real board.
    """
    problems, notes = [], []
    for ref, part in sorted(parts.items()):
        if ref in rules.dropped or ref not in new_values or (rules.only and ref not in rules.only):
            continue
        # Connectors and jumpers have no electrical value; their connections are checked above.
        if ref.startswith("J"):
            continue
        lines = [value for value, _ in bom.get(ref, [])]
        originals = [part.value] + lines
        if any(not _same_value(part.value, value) for value in lines):
            notes.append(f"{ref}: drawing {part.value!r}, bill of materials {lines}")
        wanted = rules.values.get(ref)
        if wanted:
            if not _same_value(wanted["new"], new_values[ref]):
                problems.append(f"{ref}: {new_values[ref]!r}, the rules say {wanted['new']!r}")
        elif not any(_same_value(value, new_values[ref]) for value in originals):
            problems.append(f"{ref}: {new_values[ref]!r} instead of {originals}")
    return problems, notes
