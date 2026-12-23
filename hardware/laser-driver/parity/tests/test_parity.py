"""Tests of the parity check, on a small invented circuit: the original files are private.

Run with `python3 -m unittest discover -s tests` from the `parity` folder.

What matters most is that a fault is *seen*: a check that always answers "identical" is worse than none, since lasers
are connected on the faith of its answer. Each test therefore starts from a correct board and breaks one thing.
"""

import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import compare  # noqa: E402
import copper  # noqa: E402
import original  # noqa: E402


def part(ref, package, value, *nets):
    """Builds an original part whose pads are 1 mm apart; the position is only used by the copper tests."""
    return original.Part(ref, package, value,
                         [original.Pad(i + 1, net, float(i), 0.0, "bottom") for i, net in enumerate(nets)])


# An amplifier with a feedback resistor, a sense resistor and a polarised capacitor.
OLD = {p.ref: p for p in (part("U1", "SO8", "LTC2641", "IN", "FB", "OUT"), part("R1", "0805", "10k", "OUT", "FB"),
                          part("R2", "0805", "4,7k", "FB", "GND"), part("C1", "ELEC-RAD", "2200u", "OUT", "GND"),
                          part("J1", "SIL", "CONN", "IN", "GND"))}
NEW = {"U1": {"1": "a", "2": "b", "3": "c"}, "R1": {"1": "b", "2": "c"}, "R2": {"1": "b", "2": "g"},
       "C1": {"1": "c", "2": "g"}, "J1": {"1": "a", "2": "g"}}


def differences(new, **rules):
    """Compares the example with a new board under the given rules."""
    return compare.compare_nets(OLD, new, compare.Rules.load(rules))


class Nets(unittest.TestCase):
    """Comparison of the connections."""

    def test_same_circuit(self):
        """Other net names and a resistor turned around are the same circuit."""
        self.assertEqual(differences(NEW), [])

    def test_every_single_wrong_pin_is_seen(self):
        """Moving any pin of any part to any other net must be reported."""
        nets = {net for pins in NEW.values() for net in pins.values()} | {"elsewhere"}
        for ref, pins in NEW.items():
            for pin, right in pins.items():
                for wrong in nets - {right}:
                    new = copy.deepcopy(NEW)
                    new[ref][pin] = wrong
                    self.assertTrue(differences(new), f"{ref}.{pin} on {wrong} was not seen")

    def test_polarity_is_seen(self):
        """A polarised capacitor turned around is a fault."""
        self.assertTrue(differences({**NEW, "C1": {"1": "g", "2": "c"}}))

    def test_missing_part(self):
        """A forgotten part is a fault, unless a rule drops it."""
        new = {ref: pins for ref, pins in NEW.items() if ref != "R2"}
        self.assertTrue(differences(new))
        self.assertEqual(differences(new, dropped={"R2": "test"}), [])

    def test_added_part_is_ignored_but_not_its_effect(self):
        """A new part alone changes nothing; the same part in series cuts the net."""
        self.assertEqual(differences({**NEW, "R99": {"1": "a", "2": "g"}}), [])
        self.assertTrue(differences({**NEW, "J1": {"1": "x", "2": "g"}, "R99": {"1": "a", "2": "x"}}))

    def test_declared_move_hides_nothing_else(self):
        """The rule for one pin must not hide a fault on another pin."""
        new = copy.deepcopy(NEW)
        new["J1"]["1"] = "x"
        self.assertEqual(differences(new, moved={"J1.1": "test"}), [])
        new["R2"]["2"] = "a"
        self.assertTrue(differences(new, moved={"J1.1": "test"}))

    def test_moved_pin_keeps_the_other_pin_checked(self):
        """The free pin of a two-pin part is still compared, although such a part may usually be turned around."""
        new = {**NEW, "R2": {"1": "b", "2": "elsewhere"}}
        self.assertEqual(differences(new, moved={"R2.2": "test"}), [])
        new = {**NEW, "R2": {"1": "a", "2": "elsewhere"}}
        self.assertTrue(differences(new, moved={"R2.2": "test"}))

    def test_missing_pad_matters_only_with_a_net(self):
        """A mechanical pad may disappear, a connected one may not."""
        old = {**OLD, "J2": part("J2", "SIL", "CONN", "GND", None)}
        rules = compare.Rules.load({})
        self.assertEqual(compare.compare_nets(old, {**NEW, "J2": {"1": "g"}}, rules), [])
        self.assertTrue(compare.compare_nets(old, {**NEW, "J2": {"2": "g"}}, rules))

    def test_pin_map(self):
        """A package with another numbering needs a pin map."""
        new = {**NEW, "U1": {"5": "a", "2": "b", "3": "c"}}
        self.assertTrue(differences(new))
        self.assertEqual(differences(new, pins={"U1": {"1": 5}}), [])

    def test_split_part_is_still_checked(self):
        """The successors of a part are compared pin by pin, and its double pins must really be joined."""
        split = {"U1": {"1": "Q1.1", "2": "Q1.2 Q2.2", "3": "Q2.3", "reason": "test"}}
        new = {ref: pins for ref, pins in NEW.items() if ref != "U1"}
        new |= {"Q1": {"1": "a", "2": "b"}, "Q2": {"2": "b", "3": "c"}}
        self.assertEqual(differences(new, split=split), [])
        for ref, pin in (("Q1", "1"), ("Q1", "2"), ("Q2", "2"), ("Q2", "3")):
            with self.subTest(pin=f"{ref}.{pin}"):
                wrong = copy.deepcopy(new)
                wrong[ref][pin] = "elsewhere"
                self.assertTrue(differences(wrong, split=split))
        self.assertTrue(differences({**new, "U1": NEW["U1"]}, split=split))

    def test_reason_is_required(self):
        """A difference without a reason is refused."""
        with self.assertRaises(ValueError):
            compare.Rules.load({"dropped": {"R2": " "}})


class Values(unittest.TestCase):
    """Comparison of the part values."""

    def test_numbers(self):
        """The writings found in the original files."""
        for text, value in (("5,6k", 5600), ("0R1 3W", 0.1), ("4k7", 4700), ("100nF", 1e-7), ("2200µF", 2.2e-3),
                            ("1M 0.1%", 1e6), ("120K", 120e3), ("1. 20W", 1), ("8,45k", 8450)):
            self.assertAlmostEqual(compare.number(text) / value, 1, places=9, msg=text)

    def test_wrong_value_is_seen(self):
        """A wrong value, and a value that the bill of materials contradicts."""
        bom = {"R1": [("10K", "")], "R2": [("4.7k", "")], "U1": [("LTC2641", "LTC2641CMS8-16")], "C1": [("2200µF", "")]}
        values = {"R1": "10k", "R2": "4.7k", "U1": "LTC2641-16", "C1": "2200u", "J1": "x"}
        self.assertEqual(compare.compare_values(OLD, bom, values, compare.Rules()), ([], []))
        self.assertEqual(len(compare.compare_values(OLD, bom, {**values, "R1": "100k"}, compare.Rules())[0]), 1)
        self.assertEqual(len(compare.compare_values(OLD, {**bom, "R2": [("47k", "")]}, values, compare.Rules())[1]), 1)


class Copper(unittest.TestCase):
    """Net list recomputed from the gerbers."""

    # Pads at 0, 1 and 3 mm (3937 = 10 mm in the units of the file). A track joins the first two.
    HEAD = "%FSLAX24Y24*%\n%MOIN*%\n%ADD10C,0.0100*%\n%ADD11R,0.0200X0.0200*%\n"
    PADS = "G54D11*\nX+0Y+0D03*\nX+394Y+0D03*\nX+1181Y+0D03*\n"

    def problems(self, gerber, *nets):
        """Checks three pads in a row against a copper layer."""
        row = original.Part("J1", "", "", [original.Pad(i + 1, net, x, 0.0, "bottom")
                                           for i, (net, x) in enumerate(zip(nets, (0.0, 1.0, 3.0)))])
        board = copper.Board({"bottom": copper.read_gerber(gerber)}, [])
        return copper.check_copper({"J1": row}, board, {"bottom": "bottom"})

    def test_track_open_and_short(self):
        """A right net list passes; an open net and a short are both seen."""
        gerber = self.HEAD + self.PADS + "G54D10*\nX+0Y+0D02*\nX+394Y+0D01*\nM00*\n"
        self.assertEqual(self.problems(gerber, "A", "A", "B"), [])
        self.assertTrue(self.problems(gerber, "A", "A", "A"))
        self.assertTrue(self.problems(gerber, "A", "B", "C"))

    def test_unknown_command_is_refused(self):
        """An unknown command could cut or join tracks: it must stop the check."""
        with self.assertRaises(ValueError):
            copper.read_gerber(self.HEAD + "%LPC*%\n")

    def test_hole_joins_layers(self):
        """Two layers are joined by a hole only."""
        shapes = {name: copper.read_gerber(self.HEAD + self.PADS) for name in ("top", "bottom")}
        for holes, joined in (([], False), ([(0.0, 0.0)], True)):
            board = copper.Board(shapes, holes)
            self.assertEqual(board.pad_island("top", 0, 0) == board.pad_island("bottom", 0, 0), joined)


if __name__ == "__main__":
    unittest.main()
