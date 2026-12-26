# Manual of the Laser+Smart laser / TEC driver

| Section | Content |
|---|---|
| [modulation.md](modulation.md) | range of the laser modulation, and how to change it with R345 |
| [power-supply.md](power-supply.md) | which 12 V supply to use, and what the input protection does |
| [gas-cell-safety.md](gas-cell-safety.md) | what protects the gas cell from overheating, and what is missing |
| [microphones.md](microphones.md) | how to connect the microphones, their gain, and what must be measured on the first board |
| [test-procedure.md](test-procedure.md) | how to test a new board, from the first power-up to the first laser, with a record sheet |

The way each circuit works is explained at the top of the script that draws it, in `../work/sheet_*.py`, and the program
in [`firmware/laser-smart`](../../../firmware/laser-smart/README.md).
