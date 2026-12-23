"""Cycle by cycle simulation of the two switching converters, U211 (15 V) and U401 (5 V).

Why not ngspice, like the other stages: each period needs a comparator and a latch, slow and fragile there.
Why not the formulas of the data sheets: the one of U211 says itself that it is wrong when the internal slope is much
larger than the image of the current, and it is eight times larger here.

How both converters work, in each period:

1. the switch closes, and the current of the coil rises;
2. an internal ramp and the image of this current are added, and compared with the voltage of the COMP pin;
3. the switch opens when the sum reaches COMP: a higher COMP gives a longer pulse, hence more current;
4. until the end of the period the coil empties itself through the diode, maybe down to zero.

The error amplifier drives COMP from the difference between the output and the reference.  The resistor and the two
capacitors on COMP decide whether this loop is calm or oscillates: this is what the simulation must tell.

The equations are integrated with a fixed step.  The moment when the switch opens is found inside the step: rounded to
the step, it would add a noise that a real converter does not have.

`Boost.run` and `Buck.run` look alike and are written twice on purpose.  They are executed a million times per run, and
a function call at each step would double their time.
"""
import math
from dataclasses import dataclass, field

import numpy as np

# Steps in one period.  Twice as many changes the phase margin by less than one degree.
STEPS = 60


@dataclass
class Trace:
    """One value of each signal per period, and the extremes between them.

    The values are taken when the switch closes, always at the same point of the ripple: the ripple then looks like a
    constant, and does not disturb the measurement of the loop.
    """

    time: list = field(default_factory=list)
    # Output voltage, after the second filter when there is one.
    out: list = field(default_factory=list)
    # Feedback voltage made by the divider, then the same with the test signal added: what the amplifier sees.
    sense: list = field(default_factory=list)
    seen: list = field(default_factory=list)
    # COMP pin.
    comp: list = field(default_factory=list)
    # Highest current of the coil during the period: to be compared with its saturation current.
    peak: list = field(default_factory=list)
    # Highest and lowest output voltage during the period, ripple included.
    high: list = field(default_factory=list)
    low: list = field(default_factory=list)


@dataclass
class Boost:
    """U211, TPS55340, with L211, its capacitors and the second filter.

    Values in volts, amperes, ohms, farads and henries.  The divider takes the voltage before the second filter: the
    filter is therefore outside of the loop, but it still loads it.
    """

    supply: float
    coil: float
    first: float                    # C215 to C217
    top: float                      # divider of the output voltage: R214 and R215
    bottom: float
    comp_r: float                   # on COMP: R216 with C218, and C219 alone
    comp_c: float
    comp_fast: float
    freq_r: float                   # R213
    filter_coil: float = 0.0        # 0: no second filter
    filter_c: float = 0.0
    bulk: float = 0.0               # C221, electrolytic, and its series resistance
    bulk_esr: float = 0.3
    soft: float = 47e-9             # C214
    coil_ohms: float = 0.028        # highest values of the data sheets of the coils
    filter_ohms: float = 0.061
    switch_ohms: float = 0.075      # transistor and its 15 milliohm current sensor
    diode: float = 0.45
    limit: float = 5.25             # lowest value of the data sheet
    gm: float = 360e-6
    # The next ones belong to the circuit and nobody can change them.  Typical values of the data sheet.
    reference = 1.229
    amplifier_max = 42e-6
    # Below this voltage on COMP there is no pulse at all.
    zero_duty = 1.04
    comp_high = 3.1
    comp_low = 0.75
    sense = 0.015
    # A pulse cannot be shorter: at very light load the converter must skip some of them.
    shortest = 77e-9
    longest = 0.89

    @property
    def frequency(self):
        """Switching frequency: typical value for 80 kilohm, proportional around it."""
        return 577e3 * 80e3 / self.freq_r

    def slope(self):
        """Slope added to the image of the current, in V/s: equation 5 of the data sheet."""
        wanted = self.reference * (1 + self.top / self.bottom)
        duty = 1 - self.supply / (wanted + self.diode)
        return 0.32 / self.freq_r / (16 * (1 - duty) * 6e-12) + 0.5e-6 / 6e-12

    def run(self, duration, load, inject=None, start=False):
        """Simulates `duration` seconds.

        `load(t, v)` is the output current, `inject(t)` a voltage added to the feedback.

        With `start`, U211 has just been enabled: the output is at the input voltage and the soft start begins.
        Otherwise the output begins at its set value, and the caller must drop the first milliseconds.
        """
        period = 1 / self.frequency
        step = period / STEPS
        ratio = self.bottom / (self.top + self.bottom)
        goal = self.supply - self.diode if start else self.reference / ratio
        # Coil current, voltage of the first capacitors, current of the second coil, output voltage, voltage inside
        # C221.
        current, v1, i2, v2, vb = 0.0, goal, 0.0, goal, goal
        slope, trace, time = self.slope(), Trace(), 0.0
        # Close to the value of continuous conduction: from far away, the output needs many milliseconds to settle.
        comp = slow = self.comp_low if start else self.zero_duty + slope * period * (1 - self.supply / goal)
        # 9 V: any value above the highest COMP means that the soft start is over.
        soft = 0.0 if start else 9.0
        second = self.filter_coil > 0
        for _ in range(int(duration / period)):
            fed = v1 * ratio
            added = inject(time) if inject else 0.0
            drawn = load(time, v2 if second else v1)
            trace.time.append(time)
            trace.out.append(v2 if second else v1)
            trace.sense.append(fed)
            trace.seen.append(fed + added)
            trace.comp.append(comp)
            peak, high, low = current, -1e9, 1e9
            on, elapsed = comp > self.zero_duty, 0.0
            for _ in range(STEPS):
                if on:
                    # Switch closed: the coil is between the input and the ground, the diode is blocked.
                    speed = (self.supply - current * (self.coil_ohms + self.switch_ohms)) / self.coil
                    # What is missing for the comparator to change, and how fast it is approaching.
                    before = comp - self.zero_duty - self.sense * current - slope * elapsed
                    closing = self.sense * speed + slope
                    # Time left before the comparator, the current limit or the longest duty cycle opens the switch.
                    left = min(max(before / closing, self.shortest - elapsed), (self.limit - current) / max(speed, 1.0),
                               self.longest * period - elapsed)
                    if left < step:
                        left = max(left, 0.0)
                        current += speed * left
                        peak = max(peak, current)
                        on = False
                        # The rest of the step already belongs to the second half of the period.
                        rest = step - left
                        fall = (self.supply - self.diode - v1 - current * self.coil_ohms) / self.coil
                        to_out = current * rest / step
                        current = max(current + fall * rest, 0.0)
                    else:
                        current += speed * step
                        to_out = 0.0
                    elapsed += step
                else:
                    # Switch open: the coil adds its voltage to the input and feeds the output.  The diode stops the
                    # current at zero.
                    to_out = current
                    fall = (self.supply - self.diode - v1 - current * self.coil_ohms) / self.coil
                    current = max(current + fall * step, 0.0)
                if second:
                    v1 += (to_out - i2) * step / self.first
                    # Each new value is used at once by the next line: this order keeps a filter from gaining energy.
                    i2 += (v1 - v2 - i2 * self.filter_ohms) * step / self.filter_coil
                    bulk = (v2 - vb) / self.bulk_esr
                    v2 += (i2 - drawn - bulk) * step / self.filter_c
                    vb += bulk * step / self.bulk
                    shown = v2
                else:
                    v1 += (to_out - drawn) * step / self.first
                    shown = v1
                high, low = max(high, shown), min(low, shown)
                # The error amplifier gives a current, limited, into the parts of the COMP pin.
                push = self.gm * (self.reference - v1 * ratio - added)
                push = max(-self.amplifier_max, min(self.amplifier_max, push))
                # The small capacitor and the resistor are solved together: apart, they would need a step ten times
                # smaller.
                share = step / self.comp_fast
                comp = (comp + share * (push + slow / self.comp_r)) / (1 + share / self.comp_r)
                # While the circuit starts, the soft start capacitor holds COMP down.
                comp = max(self.comp_low, min(self.comp_high, soft, comp) if soft > self.comp_low else self.comp_low)
                slow += (comp - slow) / self.comp_r * step / self.comp_c
                soft += 6e-6 / self.soft * step
            time += period
            trace.peak.append(peak)
            trace.high.append(high)
            trace.low.append(low)
        return trace


@dataclass
class Buck:
    """U401, TPS54531, with L402, its capacitors and the input filter L401.

    The input filter is simulated too.  A converter that sees its input drop takes more current, which makes it drop
    more: with a filter that is not damped enough this oscillates, and the loop alone would not show it.
    """

    supply: float
    coil: float
    first: float                    # C408 and C409
    top: float                      # divider of the output voltage: R405 and R406
    bottom: float
    comp_r: float                   # on COMP: R403 with C410, and C411 alone
    comp_c: float
    comp_fast: float
    filter_coil: float = 0.0        # 0: no input filter
    filter_c: float = 0.0           # C402 and C403
    bulk: float = 0.0               # C404
    bulk_esr: float = 0.3
    board: float = 0.0              # capacitors of the Raspberry Pi
    board_esr: float = 0.02         # with the connector
    soft: float = 10e-9             # C406
    coil_ohms: float = 0.010
    filter_ohms: float = 0.061
    switch_ohms: float = 0.10
    diode: float = 0.45
    limit: float = 6.3              # lowest value of the data sheet
    gm: float = 92e-6
    # Slope in A/s, not given by the data sheet: see `calibration` in converters.py.
    ramp: float = 1.0e6
    frequency: float = 570e3
    reference = 0.8
    amplifier_max = 7e-6
    # Pulses stop below 0.5 V on COMP, which stands for 0.16 A in the switch.  The upper value is not in the data sheet:
    # it only has to be above the current limit.
    comp_low = 0.5
    comp_high = 1.5
    gain = 20.0                     # amperes in the switch for one volt on COMP
    first_amperes = 0.16
    shortest = 105e-9
    longest = 0.90

    def run(self, duration, load, inject=None, start=False):
        """Same use as `Boost.run`; the output begins at 0 V with `start`."""
        step = 1 / self.frequency / STEPS
        ratio = self.bottom / (self.top + self.bottom)
        goal = 0.0 if start else self.reference / ratio
        # Coil current, output voltage, voltage inside the capacitors of the Raspberry Pi.
        current, v1, vp = 0.0, goal, goal
        # Current of L401, input voltage of U401, voltage inside C404.
        inlet, vin, vb = 0.0, self.supply, self.supply
        comp = slow = self.comp_low if start else 0.6
        soft = 0.0 if start else 9.0
        trace, time = Trace(), 0.0
        while time < duration:
            fed = v1 * ratio
            added = inject(time) if inject else 0.0
            drawn = load(time, v1)
            trace.time.append(time)
            trace.out.append(v1)
            trace.sense.append(fed)
            trace.seen.append(fed + added)
            trace.comp.append(comp)
            peak, high, low = current, -1e9, 1e9
            # The period gets longer when the output is low, and no pulse is made when it is 9 % too high.
            steps = STEPS * (8 if fed < 0.2 else 4 if fed < 0.4 else 2 if fed < 0.6 else 1)
            on, elapsed = comp > self.comp_low + 1e-4 and fed < 1.09 * self.reference, 0.0
            for _ in range(steps):
                if on:
                    # Switch closed: the coil is between the input and the output.
                    speed = (vin - v1 - current * (self.coil_ohms + self.switch_ohms)) / self.coil
                    # Here the comparison is made in amperes: 1 V on COMP stands for 20 A.
                    before = (comp - self.comp_low) * self.gain + self.first_amperes - current - self.ramp * elapsed
                    left = min(max(before / max(speed + self.ramp, 1.0), self.shortest - elapsed),
                               max((self.limit - current) / max(speed, 1.0), self.shortest - elapsed),
                               self.longest / self.frequency - elapsed)
                    if left < step:
                        left = max(left, 0.0)
                        taken = current * left / step
                        current += speed * left
                        peak = max(peak, current)
                        on = False
                        fall = -(self.diode + v1 + current * self.coil_ohms) / self.coil
                        current = max(current + fall * (step - left), 0.0)
                    else:
                        current += speed * step
                        taken = current
                    elapsed += step
                else:
                    # Switch open: nothing comes from the input, the coil empties itself through D401.
                    taken = 0.0
                    fall = -(self.diode + v1 + current * self.coil_ohms) / self.coil
                    current = max(current + fall * step, 0.0)
                if self.filter_coil:
                    inlet += (self.supply - vin - inlet * self.filter_ohms) * step / self.filter_coil
                    bulk = (vin - vb) / self.bulk_esr
                    vin += (inlet - taken - bulk) * step / self.filter_c
                    vb += bulk * step / self.bulk
                board = (v1 - vp) / self.board_esr if self.board else 0.0
                if self.board:
                    vp += board * step / self.board
                v1 += (current - drawn - board) * step / self.first
                high, low = max(high, v1), min(low, v1)
                # Here the soft start raises the reference, not COMP.
                push = self.gm * (min(self.reference, soft) - v1 * ratio - added)
                push = max(-self.amplifier_max, min(self.amplifier_max, push))
                share = step / self.comp_fast
                comp = (comp + share * (push + slow / self.comp_r)) / (1 + share / self.comp_r)
                comp = max(self.comp_low, min(self.comp_high, comp))
                slow += (comp - slow) / self.comp_r * step / self.comp_c
                soft += 2e-6 / self.soft * step
            time += steps * step
            trace.peak.append(peak)
            trace.high.append(high)
            trace.low.append(low)
        return trace


def loop(converter, amperes, frequencies, settle=3e-3, window=4e-3, size=1e-3, resistive=False):
    """Measures the loop like a network analyser: small sine waves are added to the feedback of the running converter.

    A loop is stable when the wave that comes back is smaller than the one sent, at the frequency where it comes back in
    phase.  `margins` tells how far the converter is from this limit.

    Returns the frequencies really used, the loop gain and the gain from COMP to the output, as complex numbers.  All
    the sine waves are sent together, each one at a multiple of 1 / `window`: they do not disturb each other.

    `settle` is the time left to the converter before the measurement; `size` the height of one wave, in volts, small
    enough to stay in normal operation.  With `resistive` the load is a resistor, like in the data sheets; otherwise it
    is a constant current, like the regulator of the laser, which damps less.
    """
    period = 1 / converter.frequency
    count = round(window / period)
    window = count * period
    bins = sorted({max(1, round(f * window)) for f in frequencies})
    # These phases spread the waves in time: all in phase, they would add up to a high peak.
    tones = [(2 * math.pi * k / window, 2.4 * n * n) for n, k in enumerate(bins)]
    goal = converter.reference * (1 + converter.top / converter.bottom)
    drawn = (lambda _, v: amperes * v / goal) if resistive else (lambda _, v: amperes)
    trace = converter.run(settle + window + 5 * period, drawn,
                          lambda t: size * sum(math.sin(w * t + phase) for w, phase in tones))
    first = round(settle / period)
    sense, seen, comp, out = (np.fft.rfft(np.array(signal[first:first + count]))[bins]
                              for signal in (trace.sense, trace.seen, trace.comp, trace.out))
    return np.array(bins) / window, -sense / seen, out / comp


def margins(frequencies, gain):
    """Returns (crossover frequency, phase margin in degrees, gain margin in dB) of a measured loop."""
    # An angle is only known to within a turn: the first one is put near -90 degrees, where an amplifier with a
    # capacitor on its output must be.
    size, phase = 20 * np.log10(np.abs(gain)), np.degrees(np.unwrap(np.angle(gain)))
    phase -= 360 * round((phase[0] + 90) / 360)
    below = np.flatnonzero(size < 0)
    if not len(below) or below[0] == 0:
        raise ValueError("the loop gain does not cross 0 dB in this range")
    # Last crossing: a resonance can bring the gain above 0 dB a second time.
    last = np.flatnonzero(size >= 0)[-1]
    if last + 1 == len(size):
        raise ValueError("the loop gain is still above 0 dB at the last frequency")
    share = size[last] / (size[last] - size[last + 1])
    cross = frequencies[last] * (frequencies[last + 1] / frequencies[last]) ** share
    margin = 180 + phase[last] + share * (phase[last + 1] - phase[last])
    # Gain margin: how far below 0 dB the loop is when the phase reaches half a turn.
    turned = np.flatnonzero((phase[1:] < -180) & (phase[:-1] >= -180))
    turned = turned[turned >= last]
    return cross, margin, -size[turned[0] + 1] if len(turned) else math.inf
