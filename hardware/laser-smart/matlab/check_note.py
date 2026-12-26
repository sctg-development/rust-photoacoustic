"""Independent check of the MATLAB note: calculates its main results again and compares them.

Why it exists: a formula copied from one program to another carries its mistakes with it.  Here the same questions are
answered by other ways: circuits are solved node by node, converters as matrices, waves as Fourier series, ripples by adding
small steps.  The net list is read by the code of the simulations, not by the one of the note.

Both programs still share the data sheets and the assumptions (laser, temperature of the box): an error there is not seen.

Run `matlab -batch laser_smart_note` first: it writes `results.json`.  Then `python3 check_note.py` (numpy needed).
The exit code is 1 when a result differs by more than its tolerance.
"""
import json
import math
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
# The only path to the board, as in the note.
BOARD_DIR = HERE.parent
sys.path.insert(0, str(BOARD_DIR / "sim"))
from spice import Board  # noqa: E402  (the path must be known first)

V = Board().value
# 4 x Boltzmann constant x 300 K, in joules: thermal noise of the resistors.
K4T = 4 * 1.380649e-23 * 300


def solve(nodes, branches, sources):
    """Voltages of a resistive or alternating circuit.

    `branches` are (node, node, admittance), `sources` are (node, voltage, admittance): a voltage behind an admittance.
    The node 0 is the ground.  Returns {node: voltage}.
    """
    index = {name: k for k, name in enumerate(nodes)}
    matrix = np.zeros((len(nodes), len(nodes)), complex)
    right = np.zeros(len(nodes), complex)
    for a, b, y in branches:
        for one, other in ((a, b), (b, a)):
            if one != 0:
                matrix[index[one], index[one]] += y
                if other != 0:
                    matrix[index[one], index[other]] -= y
    for node, volts, y in sources:
        matrix[index[node], index[node]] += y
        right[index[node]] += y * volts
    return dict(zip(nodes, np.linalg.solve(matrix, right)))


def summing(jumper, set_point, modulation):
    """Voltage at the input of U57 (1 V is 1 A), with all the resistors around it."""
    found = solve(["sum", "mod"], [("sum", "mod", 1 / V("R25")), ("sum", 0, 1 / V(jumper)), ("mod", 0, 1 / V("R6"))],
                  [("sum", set_point, 1 / V("R24")), ("mod", modulation, 1 / V("R345"))])
    return found["sum"].real


def response(frequency, g, cgd, laser):
    """Laser current for 1 V at the input of U57, with an amplifier of 3 MHz, that the note takes as perfect.

    Unknowns: inverting input, output, gate, drain, source.
    """
    s = 2j * math.pi * frequency
    # An amplifier compensated by one pole: its gain falls as 1/f, a quarter of a turn late.
    gain = 3e6 / (1j * frequency)
    c8, y22, y21, cgs = s * V("C8"), 1 / V("R22"), 1 / V("R21"), s * 9.4e-9
    cgd = s * cgd
    # One line for each unknown: the sum of the currents, except the second one, which is the amplifier.
    matrix = np.array([
        [c8 + y22, -c8, 0, 0, -y22],
        [gain, 1, 0, 0, 0],
        [0, -y21, y21 + cgs + cgd, -cgd, -cgs],
        [0, 0, g - cgd, cgd + 1 / laser, -g],
        [-y22, 0, -g - cgs, 0, y22 + g + cgs + 1 / V("R23") + s * V("C40")]])
    # The laser current is taken in the laser, not in R23: the gate and C40 take a small part of it on the way.
    drain = np.linalg.solve(matrix, [0, gain, 0, 0, 0])[3]
    return abs(drain / laser)


def distortion(mean, peak, ve):
    """Harmonics of the current at 2 kHz: the equation of the note, solved for all the points of one period together."""
    points = 512
    delay = V("R22") * V("C8") * ve / V("R23")
    turns = np.fft.fftfreq(points, 1 / points)
    # Matrix that differentiates a periodic signal, made from the Fourier transform of each point.
    derive = np.real(np.fft.ifft((2j * math.pi * 2e3 * turns)[:, None] * np.fft.fft(np.eye(points), axis=0), axis=0))
    wanted = mean + peak * np.sin(2 * math.pi * np.arange(points) / points)
    # Unknown: the logarithm of the current, so that the current stays positive.
    log = np.log(wanted)
    for _ in range(50):
        error = np.exp(log) + delay * derive @ log - wanted
        log -= np.linalg.solve(np.diag(np.exp(log)) + delay * derive, error)
    tones = np.abs(np.fft.rfft(np.exp(log)))
    return math.sqrt(np.sum(tones[2:8] ** 2)) / tones[1]


def crossing(loop):
    """(frequency, phase margin) of the last crossing of 1, found by dichotomy instead of a table."""
    low, high = 100.0, 300e3
    # Without a crossing between both ends, the dichotomy would return one of them as if it were a result.
    assert abs(loop(low)) > 1 > abs(loop(high))
    for _ in range(60):
        middle = math.sqrt(low * high)
        low, high = (middle, high) if abs(loop(middle)) > 1 else (low, middle)
    # The phase lies between 0 and -270 degrees at the crossing: no other turn is possible for these loops.
    phase = math.degrees(np.angle(loop(low)))
    return low, 180 + (phase - 360 if phase > 90 else phase)


def boost_loop(supply, load, aged, gm):
    """Loop gain of U211 as a function of the frequency, from the averaged state equations."""
    output = 1.229 * (1 + V("R214") / V("R215"))
    off = supply / (output + 0.45)
    on = 1 - off
    coil = load / off
    c1, c2 = aged * 3 * V("C215"), aged * V("C220")
    # Series resistance of 0.3 ohm for C221, 0.061 ohm for L212: same assumptions as the note.
    # States: coil, first capacitors, second coil, C220, inside of C221.
    a = np.zeros((5, 5))
    a[0, :2] = -(0.028 + on * 0.075) / V("L211"), -off / V("L211")
    a[1, :3] = off / c1, 0, -1 / c1
    a[2, 1:4] = 1 / V("L212"), -0.061 / V("L212"), -1 / V("L212")
    a[3, 2:] = 1 / c2, -1 / 0.3 / c2, 1 / 0.3 / c2
    a[4, 3:] = 1 / 0.3 / V("C221"), -1 / 0.3 / V("C221")
    b = np.array([(output + 0.45) / V("L211"), -coil / c1, 0, 0, 0])
    # Slopes in V/s: the one added by U211 (equation 5 of its data sheet), and the one of the coil current.
    slope = 0.32 / V("R213") / (16 * off * 6e-12) + 0.5e-6 / 6e-12
    modulator = 577e3 * 80e3 / V("R213") / (slope + 0.015 * supply / V("L211"))
    # The current feedback changes the state equations themselves: duty = modulator x (comp - 0.015 x coil current).
    closed = a.copy()
    closed[:, 0] -= b * modulator * 0.015

    def loop(frequency):
        """Gain around the loop at one frequency."""
        s = 2j * math.pi * frequency
        out = np.linalg.solve(s * np.eye(5) - closed, b * modulator)[1]
        comp = solve(["comp", "c"], [("comp", "c", 1 / V("R216")), ("c", 0, s * V("C218")), ("comp", 0, s * V("C219") + 1e-7)],
                     [("comp", gm / 1e-12, 1e-12)])["comp"]
        return out * comp * 1.229 / output

    return loop


def buck_loop(supply, aged):
    """Loop gain of U401 without a Raspberry Pi; the load is a constant current."""
    output = 0.8 * (1 + V("R405") / V("R406"))
    farads, coil = aged * 2 * V("C408"), V("L402")
    # Here the slopes are in A/s, because U401 is described by 20 A/V.  4.5e6 was adjusted in sim/converters.py.
    modulator = 570e3 / ((supply - output) / coil + 4.5e6)
    # The current feedback appears as a resistance in series with the coil: supply x modulator.
    a = np.array([[-(0.1284 + supply * modulator) / coil, -1 / coil], [1 / farads, 0]])
    b = np.array([supply * modulator * 20 / coil, 0])

    def loop(frequency):
        """Gain around the loop at one frequency."""
        s = 2j * math.pi * frequency
        comp = solve(["comp", "c"], [("comp", "c", 1 / V("R403")), ("c", 0, s * V("C410")), ("comp", 0, s * V("C411"))],
                     [("comp", 92e-6 / 1e-12, 1e-12)])["comp"]
        return np.linalg.solve(s * np.eye(2) - a, b)[1] * comp * 0.8 / output

    return loop


def ripple(volts, duty, frequency, coil, farads):
    """Peak to peak voltage on the capacitor of a coil filter, by adding the charge of small steps."""
    steps = 20000
    time = 1 / frequency / steps
    # The mean voltage on the coil is zero, otherwise its current would drift from one period to the next.
    drive = np.where(np.arange(steps) < duty * steps, volts * (1 - duty), -volts * duty)
    current = np.cumsum(drive) * time / coil
    charge = np.cumsum(current - current.mean()) * time
    return np.ptp(charge) / farads


def noise(jumper, mean, supply):
    """Noise of the laser current at 2 kHz in A/sqrt(Hz): each source is sent alone through the solved circuit."""
    loaded = V("R5") / (V("R5") + 6.2e3)
    set_gain, mod_gain = summing(jumper, 1, 0), summing(jumper, 0, 1)
    # 6.6: usual ratio between the peak to peak value and the rms value of a random noise.
    amplifier = 1.5e-6 / 6.6 / math.sqrt(10)
    # Thermal noise of the resistors that meet at the node: 4kT times the resistance seen from it.
    seen = solve(["sum", "mod"], [("sum", "mod", 1 / V("R25")), ("sum", 0, 1 / V(jumper) + 1 / V("R24")),
                                  ("mod", 0, 1 / V("R6") + 1 / V("R345"))], [("sum", 1e12, 1e-12)])["sum"].real
    s = 2j * math.pi * 2e3
    rail = solve(["rail", "cap"], [("rail", "cap", 1 / 0.03), ("cap", 0, s * V("C90"))], [("rail", 1, 1 / (s * V("L9")))])
    # Part of a disturbance of the laser supply that reaches the current, through the capacitance of Q2 (6 nF).
    couple = (2 * math.pi * 2e3) ** 2 * V("R22") * V("C8") * V("R21") * 6e-9
    share = mean / (5 * set_gain)
    # The audio DAC makes the same noise whatever the amplitude of the modulation.
    return math.sqrt(sum(x * x for x in (
        22e-9 * share * set_gain * loaded, 10e-9 * set_gain * loaded, 2.1e-5 / math.sqrt(20e3) * mod_gain,
        amplifier * set_gain, amplifier, 3e-5 * supply / 100 * abs(rail["rail"]) * couple))
        + K4T * (seen + V("R22") + V("R23") + set_gain ** 2 * (V("R2") + V("R3"))))


def laser_supply(*switched):
    """Voltage of U36: the current of the upper resistors goes through R136, and U36 keeps 1.25 V on them."""
    return 1.25 + V("R136") * sum(1.25 / V(ref) for ref in ("R137",) + switched)


def results():
    """Every result, `{name in results.json: (value, relative tolerance)}`."""
    top, middle, bottom = V("R231"), V("R232"), V("R233")
    chain = 0.5 / bottom
    found = {"Vhigh": chain * (top + middle + bottom), "Vlow": 0.5 + 0.5 / (middle + bottom) * top}
    supply = found["Vlow"]
    # Balance of the currents at the enable pin, in the worst case of each part.
    found["VstartWorst"] = 1.3 + 1.01 * V("R211") * (1.3 / (0.99 * V("R212")) + 1.3 / 400e3)
    found["VstopLow"] = 0.74 + 0.99 * V("R211") * (0.74 / (1.01 * V("R212")) + 0.74 / 1.6e6)
    # The three resistors of U213 carry the same current when the low comparator is at its lowest threshold, 0.4925 V.
    found["VlowMin"] = 0.4925 + 0.4925 / (1.01 * middle + 1.001 * bottom) * 0.999 * top
    found["V15"] = output = 1.229 + 1.229 / V("R215") * V("R214")
    duty, f15 = 1 - supply / (output + 0.45), 577e3 * 80e3 / V("R213")
    # The coil gives its current to the output only while the switch is open.
    found["Ipk15"] = 1.5 / (1 - duty) + supply * duty / f15 / V("L211") / 2
    found["fc15"], found["pm15"] = crossing(boost_loop(supply, 1.5, 0.5, 440e-6))
    found["V5"] = five = 0.8 + 0.8 / V("R406") * V("R405")
    share = (five + 0.45) / (found["Vhigh"] + 0.45)
    found["Ipk5"] = 5 + (found["Vhigh"] - five) * share / 570e3 / V("L402") / 2
    found["fc5"], found["pm5"] = crossing(buck_loop(found["Vhigh"], 0.5))
    found["VlaserDiode"], found["VlaserQcl"] = diode, qcl = laser_supply("R201"), laser_supply("R201", "R202", "R203", "R204")
    found["gainLow"], found["gainHigh"] = summing("R100", 1, 0), summing("R101", 1, 0)
    found["dacLoss"] = 1 - solve(["dac"], [("dac", 0, 1 / V("R5"))], [("dac", 1, 1 / 6.2e3)])["dac"].real
    found["ImodLow"], found["ImodHigh"] = (summing(ref, 0, 2.1 * math.sqrt(2)) for ref in ("R100", "R101"))
    found["IshortDiode"], found["IshortQcl"] = (diode - 1.2) / 3, (qcl - 9) / 4
    found["Ilim"] = 5 * V("R222") / (V("R221") + 23.7e3 + V("R222"))
    # The same corners as the note: transconductance cold and hot, three capacitances.
    slopes = [x / math.log(10) for x in (0.18, 0.30)]
    for name, mean, laser in (("diode10k", 0.1, 2), ("qcl10k", 0.7, 3)):
        found[name] = max(response(1e4, mean / ve, cgd, laser) for ve in slopes for cgd in (2e-9, 6e-9, 9e-9))
    found["thdDiode"], found["thdQcl"] = distortion(0.1, 0.07, slopes[0]), distortion(0.7, 0.2887, slopes[0])
    found["fTec"] = fast = 750e6 / (V("R28") * 1e-3 * V("C28") * 1e12)
    # Both sides move in opposite directions: twice the ripple of one.
    found["ripTec"] = 2 * ripple(12, 0.75, fast, V("L2"), V("C17")) / (2 + V("R59"))
    # Slope of the thermistor voltage at 25 degC, from two temperatures 0.02 K apart.
    ratio = [2.5 * r / (r + 1e4) for r in (1e4 * math.exp(3950 * (1 / t - 1 / 298.15)) for t in (298.14, 298.16))]
    found["stepK"] = 2.5 / 65536 / ((ratio[0] - ratio[1]) / 0.02)
    # Losses of U401 at 5 A: conduction, switching, gate, own supply (data sheet p. 18).
    watts = 25 * 0.12 * five / 12 + 0.5e-9 * 144 * 5 * 570e3 + 22.8e-9 * 570e3 + 0.11e-3 * 12
    found["T401at5"] = 50 + 55 * watts
    found["T4bare"] = 50 + 50 * 7 * (0.4 + 1.25 * (1 / V("R137") + 1 / V("R201")))
    # Junction to case, grease, heat sink.
    found["T4"] = 50 + (found["T4bare"] - 50) / 50 * (5 + 0.5 + 14)
    found["noiseDiode"] = noise("R100", 0.1, diode)
    found["noiseQcl"] = noise("R101", 0.7, qcl)
    found["micSum"] = math.sqrt((39.8e-7) ** 2 + (4.2 * 10 ** (-122 / 20)) ** 2 + K4T * V("R456") * 20e3)
    found["dVcell"] = ripple(12, 0.5, 100e3, V("L432"), V("C434"))
    found["Pq2Qcl"] = (qcl - 9 - 0.7 * 4) * 0.7
    # 1 % by default.  The margins are in degrees, and the full circuit holds effects that the formula leaves out.
    loose = {"qcl10k": 0.02, "diode10k": 0.02, "thdQcl": 0.03, "thdDiode": 0.03, "pm15": 0.02, "pm5": 0.03}
    return {name: (value, loose.get(name, 0.01)) for name, value in found.items()}


def main():
    """Prints each comparison; returns 0 when all of them agree."""
    note = json.loads((HERE / "results.json").read_text())
    wrong = 0
    for name, (value, tolerance) in results().items():
        gap = value / note[name] - 1
        good = abs(gap) <= tolerance
        wrong += not good
        print(f"  {'ok ' if good else 'BAD'}  {name:12s} note {note[name]:12.5g}   python {value:12.5g}   {100 * gap:+6.2f} %")
    print(f"{wrong} difference(s). Not compared: {', '.join(sorted(set(note) - set(results())))}")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
