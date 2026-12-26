"""Electrical checks of the routed board, that the rules of KiCad do not make: voltage drops, vias, loops of the converters.

    python3 route_check.py <final.kicad_pcb> <folder for the reports>      (with the Python of KiCadRoutingTools)

The limits of the drops were written before the first routing, from the needs of the circuits.  The second check (no track
and no via above its rated current, IPC tables, 10 degrees of rise) was added after the first one: every drop was good,
and 4.5 A went through a single via.
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
KRT = os.environ.get("KRT", os.path.join(HERE, "..", "..", "..", "..", "KiCadRoutingTools"))

# net -> (sources, {pad: amperes}, limit in volts).  Largest currents of each circuit, all at the same time.
# 0.05 V: loss without effect on a regulated supply.  Shorter limits have their reason beside them.
PATHS = {
    "Net-(J7-Pin_3)": (["J7.3", "J7.4"], {"F211.1": 8.6}, 0.02),
    "12V_FUSED": (["F211.2"], {"Q213.2": 8.6}, 0.02),
    "Net-(Q213-S)": (["Q213.3"], {"Q214.3": 8.6}, 0.02),
    "+12V": (["Q214.2"], {"L211.1": 1.7, "L6.1": 1.5, "F431.1": 2.5, "L401.1": 2.4, "U4.1": 0.5}, 0.05),
    "Net-(D2-K)": (["L6.2"], {"RL1.3": 3.0}, 0.05),
    "+12V_PUIS_TEC1": (["RL1.1"], {"Q71.3": 3.0, "Q81.3": 3.0}, 0.05),
    "Net-(Q71-D)": (["Q71.2"], {"L2.1": 3.0}, 0.02), "Net-(Q81-D)": (["Q82.2"], {"L3.1": 3.0}, 0.02),
    # The voltage of this net is the measure of the current: 150 mV at 3 A in 0.05 ohm.  3 mV are 2 %.
    "Net-(Q72-S)": (["Q72.3"], {"R33.1": 1.5, "R64.1": 1.5}, 0.006),
    # Outside of the regulation: these drops only cost power.
    "TEC-": (["L2.2"], {"J6.1": 3.0}, 0.05), "Net-(C17-Pad1)": (["L3.2"], {"R59.1": 3.0}, 0.05),
    "TEC+": (["R59.2"], {"J6.10": 3.0}, 0.05),
    "Net-(U401-VIN)": (["L401.2"], {"U401.2": 2.4}, 0.05), "Net-(D401-K)": (["U401.8"], {"L402.1": 5.0}, 0.05),
    # The Raspberry Pi 5 reports a low supply under 4.63 V; the converter gives 5.26 V to cover this drop and the pins.
    "+5V_PI": (["L402.2"], {"J401.2": 2.5, "J401.4": 2.5}, 0.05),
    "Net-(D211-A)": (["L211.2"], {"D211.2": 1.7}, 0.02), "Net-(D211-K)": (["D211.1"], {"L212.1": 1.5}, 0.02),
    "+15V_LASER": (["L212.2"], {"JP25.1": 1.5}, 0.05), "Net-(JP25-C)": (["JP25.2"], {"U36.3": 1.5}, 0.05),
    "Net-(U36-VO)": (["U36.2"], {"L9.1": 1.5}, 0.05), "+VLASER_01": (["L9.2"], {"FU1.2": 1.5}, 0.05),
    "Net-(FU1-Pad1)": (["FU1.1"], {"RL3.3": 1.5}, 0.05), "LASER1+": (["RL3.4"], {"J6.4": 1.5}, 0.05),
    "LASER1-": (["J6.7"], {"RL2.3": 1.5}, 0.05), "COURANT_LASER": (["RL2.4"], {"Q2.2": 1.5}, 0.05),
    "GENE_1": (["Q2.3"], {"R23.1": 1.5}, 0.005),
    # Gas cell: 2.5 A for the heater and 2 A for the Peltier, through the thermostat.
    "Net-(F431-Pad2)": (["F431.2"], {"J431.1": 4.0}, 0.05),
    "Net-(J431-THERMOSTAT-Pad4)": (["J431.4"], {"L431.1": 4.0}, 0.05),
    "Net-(D431-K)": (["L431.2"], {"J431.2": 2.0, "J431.3": 2.5}, 0.05),
    "Net-(J431-PELTIER-)": (["J431.5"], {"L432.2": 2.0}, 0.05), "Net-(D431-A)": (["L432.1"], {"Q431.2": 2.0}, 0.05),
    "Net-(D432-A)": (["J431.6"], {"Q432.2": 2.5}, 0.05),
    # Return of everything to the 12 V connector, on the ground plane.
    "GND": (["J7.1", "J7.2"], {"R23.2": 1.7, "R33.2": 0.8, "R64.2": 0.8, "Q431.3": 1.0, "Q432.3": 1.5, "D401.2": 2.4,
                               "U4.2": 0.1, "C4.2": 0.3}, 0.03),
}


def main():
    """Runs the calculation of the drops and prints one line per net; returns False when a limit is passed."""
    # The tool of the router solves the real copper, areas included, as a mesh of resistors.  Only the currents are ours.
    board, folder = sys.argv[1:3]
    loads, report = os.path.join(folder, "loads.json"), os.path.join(folder, "drops.json")
    with open(loads, "w", encoding="utf-8") as file:
        json.dump({"nets": {net: {"sources": source, "loads": load} for net, (source, load, _) in PATHS.items()}}, file, indent=1)
    done = subprocess.run([sys.executable, "-X", "utf8", os.path.join(KRT, "py_tools", "check_power_drop.py"), board,
                           "--loads", loads, "--json", report], capture_output=True, text=True, check=False)
    # Its text is kept: it gives the position of each track and via with its current, to find the narrow place.
    with open(os.path.join(folder, "drops.log"), "w", encoding="utf-8") as file:
        file.write(done.stdout + done.stderr)
    with open(report, encoding="utf-8") as file:
        return judge(json.load(file))


def judge(result):
    """Compares the report with the limits.  A net without a result is a fault: a check that did not run proves nothing."""
    # By name, because the tool leaves out a net that it does not find, without an error.
    good, nets = True, {net["net"]: net for net in result["nets"]}
    for name, (_, loads, limit) in PATHS.items():
        drops = {load["pad"]: load.get("drop_mv") for load in nets.get(name, {}).get("loads", [])}
        missing = [pad for pad in loads if drops.get(pad) is None]
        worst = max((drops[pad] / 1000 for pad in loads if pad not in missing), default=0.0)
        # The number of tracks and vias that would heat by more than 10 degrees with these currents.
        hot = nets.get(name, {}).get("over", 0)
        fault = "NO PATH TO " + " ".join(missing) if missing else "TOO MUCH" if worst > limit \
            else f"{hot} TRACKS OR VIAS ABOVE THEIR CURRENT" if hot else ""
        good &= not fault
        print(f"  {'BAD ' if fault else 'ok  '} {name:28} {worst * 1000:6.1f} mV of {limit * 1000:.0f} "
              f"at {sum(loads.values()):.1f} A {fault}")
    return good


if __name__ == "__main__":
    sys.exit(0 if main() else 1)
