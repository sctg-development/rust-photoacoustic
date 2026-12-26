# Overheating of the gas cell

**The gas cell has no protection of its own today** (December 2026): no thermostat, no thermal fuse.

| Failure | What stops the heating |
|---|---|
| thermistor cut or in short circuit | the program, at once |
| cell above 75 degrees, hot side of the Peltier above 70 degrees | the program |
| program stuck | the watchdog, after 1 s; the resistors of the board then hold both commands at zero |
| short circuit of the heating resistor | fuse F431 |
| **Q432 fails as a short circuit** | **nothing: the resistor stays at 30 W until the 12 V is removed** |
| **thermistor no longer in contact with the cell** | **nothing: the program reads a cold cell and heats** |

The last two need a protection fixed on the cell. The board is ready for it: contacts 1 and 4 of J431 carry the 12 V of
both loads through the thermostat. It must be normally closed, carry 4 A at 12 V DC, and open above the highest
temperature in use (65 degrees) and above the limit of the program (75 degrees).

## Thermostat chosen

**KSD9700, 80 degrees, normally closed** (for example KSD9700-80/5JSB/080A, LCSC C51934112): it opens at 80 +/- 5 degrees
and carries 5 A. Its data sheet only gives this current at 250 V AC: try it at 12 V DC with both loads before relying on
it. The stainless steel cell and its seals stand this temperature.

- Fix it on the metal of the cell, near the heating resistor, pressed and with thermal paste. Its case is metal: insulate
  it from the cell if the two must not touch.
- Several versions exist under almost the same name. Before mounting it, measure with an ohmmeter that it is closed when
  cold and that it opens in hot air.
- After a trip it closes again alone, but only at 60 +/- 10 degrees. A cell used at 65 degrees therefore stays without
  heating until it has cooled down: look for the cause, do not wait for it to come back.

Until a thermostat is fitted, contacts 1 and 4 must be joined in the cable, and the heating must not be used without
somebody present.
