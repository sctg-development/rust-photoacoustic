# 12 V supply

Use a regulated 12 V supply, +/- 5 %, 10 A. Everything at its maximum takes 8.6 A, plus what is plugged on J8.

## What the input does

| Voltage on J7 | Board |
|---|---|
| reversed | off, no damage, the fuse does not blow |
| below 10.0 V | off |
| 10.0 V to 13.4 V | on |
| above 13.4 V, 24 V supply plugged by mistake | off, no damage |

U213 watches the voltage and closes or opens Q213 and Q214, on page 6 of the schematic. It is needed because the drivers of
the TEC bridge are destroyed at 14 V, and then the bridge, and maybe the laser.

- With the tolerances the high limit is between 13.2 V and 13.65 V, and the low one between 9.8 V and 10.2 V.
- After a fault the board comes back alone, 36 ms after the voltage is again between 10.5 V and 12.7 V (12.3 V in the worst
  case). The laser does not: the program always starts with it off.
- **No sign tells that U213 has cut**: no light is on. Measure the voltage on J7 first.

- The 15 V converter U211 must start whenever U213 accepts the input. With R211 = 62k it starts at 7.8 V, between 6.4 V and 9.73 V
  with the tolerances, and U213 opens at 9.82 V or above. It stops between 5.3 V and 8.4 V. Do not raise R211: with 82k, some
  boards would not start at 12 V, without any message.

## Limits of this protection

- It does not limit the current: F211 (10 A) does. A short circuit on the board or on J8 blows it.
- Above 24 V for more than an instant, D5 heats and blows F211 or fails. 28 V supplies are not covered.
- A supply that rises to 24 V while the board works is cut in 4 us. The result in `../sim/README.md` is for a supply of
  25 A at most. A battery, able to give 100 A, would pass the 14 V for a moment.
- J8 is behind the protection. Large capacitors or a load of more than 2 A on it make the start harder for Q213 and Q214:
  run `../sim/supply.py` with the new values before using them.

## Changing the limits

High limit = 0.5 V x (R231 + R232 + R233) / R233. Low limit = 0.5 V x (R231 + R232 + R233) / (R232 + R233). R231 and R233 are
0.1 % parts: with 1 % ones, the high limit could reach 13.9 V, too close to the 14 V of the drivers.
