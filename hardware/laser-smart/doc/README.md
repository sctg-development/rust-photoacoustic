# Manual of the Laser+Smart laser / TEC driver

| Section | Content |
|---|---|
| [modulation.md](modulation.md) | range of the laser modulation, and how to change it with R345 |
| [laser_cable_limits.ipynb](laser_cable_limits.ipynb) | length and wire of the laser cable, modulation of two diodes, failed set-point: limit values, with the calculation |
| [power-supply.md](power-supply.md) | which 12 V supply to use, and what the input protection does |
| [gas-cell-safety.md](gas-cell-safety.md) | what protects the gas cell from overheating, and what is missing |
| [microphones.md](microphones.md) | how to connect the microphones, their gain, and what must be measured on the first board |
| [calculation note](../matlab/README.md) | the calculations behind the values, the margins, and the limits that are not met |
| [placement.md](placement.md) | size, enclosure, place of each function, heat sinks, and how to move a part |
| [routing.md](routing.md) | layers, copper drawn by rule, router, checks |
| [test-procedure.md](test-procedure.md) | how to test a new board, from the first power-up to the first laser, with a record sheet |

The way each circuit works is explained at the top of the script that draws it, in `../work/sheet_*.py`, and the program
in [`firmware/laser-smart`](../../../firmware/laser-smart/README.md).
