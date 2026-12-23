"""Runs ngspice circuits from Python, with the simulator that KiCad contains: nothing else to install.

The passive parts are read from the net list of the board, so a simulation follows the schematic: when somebody changes
a resistor, the next run uses the new value.  Only what a net list cannot describe is written by hand: the behaviour of
the integrated circuits, the laser, the TEC.
"""
import ctypes
import re
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "parity"))
import compare  # noqa: E402

LIBRARY = "/Applications/KiCad/KiCad.app/Contents/Frameworks/libngspice.0.dylib"
NETLIST = HERE.parent / "kicad" / "laser_driver.net"


class _Complex(ctypes.Structure):
    """Complex number of ngspice."""

    _fields_ = [("re", ctypes.c_double), ("im", ctypes.c_double)]


class _Vector(ctypes.Structure):
    """`vector_info` of sharedspice.h: one result."""

    _fields_ = [("name", ctypes.c_char_p), ("type", ctypes.c_int), ("flags", ctypes.c_short),
                ("real", ctypes.POINTER(ctypes.c_double)), ("cplx", ctypes.POINTER(_Complex)),
                ("length", ctypes.c_int)]


class Spice:
    """One simulator.  ngspice keeps global variables, so a process can only have one of them."""

    _library = None

    def __init__(self):
        self.log = []
        if Spice._library is None:
            Spice._library = self._load()

    def _load(self):
        lib = ctypes.CDLL(LIBRARY)
        lib.ngGet_Vec_Info.restype = ctypes.POINTER(_Vector)
        text = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_void_p)
        leave = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_int, ctypes.c_bool, ctypes.c_bool, ctypes.c_int,
                                 ctypes.c_void_p)
        # The callbacks must stay referenced: Python would free them while ngspice still calls them.
        self._keep = (text(self._print), text(lambda *_: 0), leave(lambda *_: 0))
        lib.ngSpice_Init(*self._keep, None, None, None, None)
        return lib

    def _print(self, line, _number, _user):
        self.log.append(line.decode(errors="replace"))
        return 0

    def run(self, deck, analysis, *names):
        """Loads `deck` (text), runs `analysis` and returns one numpy array for each name of `names`.

        Raises RuntimeError with the last messages of ngspice when the simulation fails: an incomplete result looks
        like a good one on a graph.
        """
        lib = Spice._library
        lib.ngSpice_Command(b"destroy all")
        lib.ngSpice_Command(b"remcirc")
        lines = ["* " + analysis, *deck.strip().splitlines(), ".end"]
        array = (ctypes.c_char_p * (len(lines) + 1))(*[line.encode() for line in lines], None)
        if lib.ngSpice_Circ(array) or lib.ngSpice_Command(analysis.encode()):
            raise RuntimeError("\n".join(self.log[-15:]))
        results = [self._vector(name) for name in names]
        # ngspice can give up in the middle and still report a success.  The end of a normal run is never exactly the
        # time asked, hence the 0.1 %.
        if analysis.startswith("tran") and "time" in names:
            words = analysis.split()
            if results[names.index("time")][-1] < 0.999 * self._seconds(words[2]):
                raise RuntimeError("stopped before the end\n" + "\n".join(self.log[-15:]))
        return results

    @staticmethod
    def _seconds(text):
        """Time of an analysis in seconds: `250m`, `1.2u` or `3e-6`."""
        scale = {"m": 1e-3, "u": 1e-6, "n": 1e-9}.get(text[-1])
        return float(text[:-1]) * scale if scale else float(text)

    def _vector(self, name):
        found = Spice._library.ngGet_Vec_Info(name.encode())
        if not found or not found.contents.length:
            raise RuntimeError(f"no result {name}\n" + "\n".join(self.log[-15:]))
        vector = found.contents
        if vector.cplx:
            raw = np.ctypeslib.as_array(ctypes.cast(vector.cplx, ctypes.POINTER(ctypes.c_double)), (vector.length, 2))
            return raw[:, 0] + 1j * raw[:, 1]
        # Copied: the next run frees the memory of this one.
        return np.array(np.ctypeslib.as_array(vector.real, (vector.length,)))


class Board:
    """Net list of the board."""

    def __init__(self, path=NETLIST):
        self.values, self.pins = compare.read_kicad(path.read_text())
        # Two nets with the same name would be joined without any message: `Net-(U56-+)` and `Net-(U56--)` for instance.
        nets = {net for pins in self.pins.values() for net in pins.values()}
        if len({self._name(net) for net in nets}) != len(nets):
            raise ValueError("two nets get the same name in ngspice")

    @staticmethod
    def _name(net):
        """Name of a net with the characters that ngspice accepts."""
        return "0" if net == "GND" else re.sub(r"[^a-z0-9]", "_", net.lower().replace("+", "plus"))

    def net(self, pin):
        """Net of a pin such as `U57.3`, in a form that ngspice accepts."""
        ref, number = pin.split(".")
        return self._name(self.pins[ref][number])

    def value(self, ref):
        """Value of a passive part, in ohms, farads or henries."""
        return compare.number(self.values[ref])

    def passives(self, refs, **changed):
        """Lines for the resistors, capacitors and inductors `refs`.  `changed` replaces values, to try another one."""
        lines = []
        for ref in refs.split():
            value = changed.get(ref, self.value(ref))
            lines.append(f"{ref} {self.net(ref + '.1')} {self.net(ref + '.2')} {value:g}")
        return "\n".join(lines)


def cross(time, signal, level, rising=True, after=0.0):
    """First time when `signal` passes `level` after `after`; None when it never does."""
    above = signal > level if rising else signal < level
    index = np.flatnonzero(above & (time > after))
    return time[index[0]] if len(index) else None
