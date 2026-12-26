"""Where the parts of the Laser+Smart board go, and why: data only, read by place_board.py.

All sizes are in millimetres, x to the right and y down, from the top left corner of the board seen from the top.
The board has no size imposed: it only has to enter the round enclosure (see doc/placement.md).  The parts are in three
families:

1. MECHANICS: outline, holes, connectors, heat sinks.  A person or another object touches them.
2. POSES: the parts whose place has an electrical reason (loop of a converter, path of a large current).
3. ZONES: the small parts.  A program puts them near the pins that they serve, inside the area of their function; its
   result is kept in placement_auto.json, so that the same board comes out each time.

Every pose gives the CENTRE OF THE COURTYARD (the area reserved for the part), not the origin of the footprint: this makes
the plan readable as a set of boxes, whatever the drawing habits of each library.
"""

# ---------------------------------------------------------------------------------------------------------- mechanics
# The diagonal is 241 mm, for an inner width of 248 mm: the largest rectangle that leaves room for the wires on its sides.
WIDTH, HEIGHT, CORNER = 180.0, 160.0, 3.0

# The Raspberry Pi lies under the board, its components towards us, as with any HAT.  Its sockets (USB, network) are higher
# than the 40-pin connector: the board has a notch in front of them.  88 = length of the Pi with its sockets.
PI_X = WIDTH - 88.0
NOTCH_X, NOTCH_Y = PI_X + 65.5, 57.0
# Pin 1 of the 40-pin connector and the four M2.5 holes, from the corner of the Pi (mechanical drawing of the HAT).
PI_PIN1 = (PI_X + 8.37, 4.77)
PI_HOLES = [(PI_X + 3.5, 3.5), (PI_X + 61.5, 3.5), (PI_X + 3.5, 52.5), (PI_X + 61.5, 52.5)]
# M3, one near each corner.  The top right corner is held by the Pi and by the hole under the notch.
BOARD_HOLES = [(5.0, 5.0), (5.0, 155.0), (175.0, 155.0), (175.0, 62.0), (87.0, 5.0)]

# Heat sinks for TO-220, 35 x 13 mm, any height: name -> (transistor, centre x, centre y, turn).  With the turn 0 the
# transistor is in the lower pocket and shows its pins to the bottom of the board.  Each heat sink takes the voltage of the
# metal tab of its transistor, so they never touch each other.
HEAT_SINKS = {
    "HS1": ("U4", 101.0, 66.0, 0),
    "HS2": ("U36", 101.0, 121.8, 180),
    # The source of Q2 goes into R23: they face each other, so this path, which carries the laser current, is short.
    "HS3": ("Q2", 126.0, 136.2, 0),
    "HS4": ("R23", 126.0, 151.2, 180),
}

# ------------------------------------------------------------------------------------------------ parts with a reason
# reference -> (x, y, turn): centre of the courtyard, turn counter-clockwise in degrees.
POSES = {
    # --- Gas cell, top left: connectors on the edge, then the filter, then the switches ---
    "J431": (10.0, 18.0, 90), "J432": (5.2, 34.5, 90),
    "L432": (24.0, 10.0, 180),
    # Loop of the Peltier: Q431, D431 and C431/C432 carry the edges at 100 kHz, so they touch.
    "Q431": (39.0, 7.5, 180), "D431": (38.0, 15.5, 180), "C431": (48.5, 8.0, 90), "C432": (48.5, 14.8, 90),
    "Q432": (39.0, 31.0, 180), "D432": (38.0, 23.0, 180), "C433": (25.8, 23.0, 0),
    "L431": (17.4, 28.2, 0), "F431": (17.5, 33.4, 180),

    # --- Supply of the Raspberry Pi: it ends at the 5 V pins of the connector, 5 A ---
    # Loop C405, U401, D401 first: the diode over the circuit, the capacitor between them on the left.
    "U401": (72.0, 29.0, 0), "D401": (72.0, 19.8, 180), "C405": (65.8, 25.4, 90),
    # The bootstrap capacitor joins pin 1 and pin 8: between the circuit and the diode, its two wires are very short.
    "C407": (72.2, 25.1, 0),
    "C403": (62.6, 26.0, 90), "C402": (59.2, 26.0, 90),
    "L402": (85.3, 21.5, 0), "C408": (90.0, 11.0, 90), "C409": (86.0, 11.0, 90),
    "C404": (59.5, 17.0, 90), "L401": (59.5, 7.0, 180), "C401": (65.3, 7.0, 90),

    # --- 12 V input, left edge: connector, fuse, protection, in the direction of the current ---
    "J7": (8.7, 50.5, 90), "J8": (8.7, 63.5, 90), "F211": (25.5, 49.8, 0), "D5": (39.5, 57.0, 0),
    "Q213": (40.5, 49.8, 180), "Q214": (55.0, 49.8, 0), "C58": (24.5, 63.5, 0),
    # Filter and relay of the supply of the TEC.
    "L6": (72.0, 55.5, 270), "C59": (72.0, 73.5, 0), "RL1": (52.5, 77.0, 180),

    # --- TEC bridge, above the laser connector.  The two low transistors are side by side: they share R33 and R64 ---
    # D1 protects the laser against a surge that comes by its cable: it must meet the surge first.
    "J6": (48.0, 156.8, 90), "D1": (28.5, 155.5, 0),
    "L2": (33.0, 141.0, 270), "L3": (58.5, 141.0, 270), "C18": (42.6, 147.0, 90), "C17": (49.3, 147.0, 90),
    "R59": (59.0, 151.0, 0),
    "Q71": (29.0, 127.5, 270), "Q72": (37.0, 127.5, 270), "Q82": (54.0, 127.5, 270), "Q81": (62.0, 127.5, 270),
    "R33": (43.0, 118.6, 90), "R64": (47.4, 118.6, 90), "C22": (30.0, 118.5, 0), "C23": (61.5, 118.5, 0),
    "C24": (61.5, 115.3, 0),
    "U9": (39.0, 109.0, 270), "U10": (56.5, 109.0, 270), "U11": (36.0, 95.5, 0),
    # The capacitors of U11 and U12, each in front of its pin: oscillator, slow start, reference, supply.
    "C28": (43.2, 90.6, 0), "C26": (30.4, 95.0, 0), "C25": (30.4, 97.4, 180), "C34": (30.7, 100.3, 90), "R63": (32.4, 88.1, 0),
    "C31": (30.4, 90.05, 0), "R34": (25.9, 94.2, 180), "C77": (42.1, 104.3, 180), "C32": (52.2, 102.2, 180), "C35": (52.2, 104.2, 0),
    "C46": (18.0, 78.5, 0),

    # --- 15 V of the laser.  Loop U211, D211, C215 first, as for the 5 V ---
    "U211": (93.0, 87.5, 0), "D211": (93.0, 80.7, 180), "C215": (100.0, 83.5, 270), "C216": (103.9, 83.5, 270),
    "C217": (107.8, 83.5, 270), "L211": (80.5, 91.5, 90), "C213": (89.2, 91.3, 0), "C211": (90.5, 95.45, 0), "C212": (90.5, 99.6, 0),
    "L212": (113.2, 80.5, 0), "C221": (122.0, 82.5, 0),
    "C214": (93.2, 91.6, 0), "C219": (98.3, 88.6, 90),

    # --- Laser: regulator, filter, fuse, relays.  The current goes round without crossing itself ---
    "L9": (91.0, 108.2, 180), "SW1": (105.5, 106.0, 0), "JP25": (114.2, 104.0, 0),
    "C90": (72.5, 111.0, 180), "FU1": (72.5, 122.0, 0), "RL3": (72.6, 143.0, 90), "RL2": (79.4, 143.0, 90),
    "C4": (127.5, 66.0, 180),
    # Capacitors of the small circuits, in front of the pin that they serve.
    "C116": (129.3, 81.8, 0), "C1": (136.2, 84.6, 180), "R1": (139.0, 116.95, 0), "C127": (139.0, 119.0, 180),
    "C10": (85.2, 143.6, 270), "C9": (93.7, 154.0, 180), "C7": (124.0, 114.7, 270),
    "C227": (162.25, 90.4, 0), "R229": (163.6, 88.2, 180), "C225": (151.3, 91.7, 180), "C222": (157.6, 93.6, 0),
    "C349": (124.5, 53.2, 90), "C336": (135.7, 57.4, 270), "C335": (135.8, 53.65, 90), "R342": (136.6, 50.4, 90), "R341": (131.4, 56.1, 0), "R336": (138.6, 59.1, 0),
    "C337": (145.0, 57.0, 270), "R344": (145.4, 60.9, 0), "R343": (149.6, 60.9, 180), "JP4": (125.0, 126.15, 90),

    # --- Processor: over the Raspberry Pi, far from the power.  USB and key on the right edge ---
    "U301": (134.0, 30.0, 0), "J302": (175.8, 74.0, 90), "J211": (174.0, 92.5, 90),
    # Around the processor by hand.  Its pins are 0.4 mm apart and a via is 0.6 mm wide: the signals must fan out on the top
    # before their via.  So each side keeps 1.5 mm free, and the parts stand where a supply or clock pin needs them.
    # Memory above: its six wires go up under its body.  C305 is the 1.1 V of pin 50, C303 the output of the 1.1 V regulator.
    "U302": (130.4, 19.5, 0), "C305": (133.9, 24.2, 90), "C303": (137.5, 23.6, 90), "C311": (139.4, 23.6, 90),
    "C315": (136.9, 17.4, 0), "R302": (138.6, 20.5, 180), "R301": (127.6, 24.3, 90), "C314": (125.0, 25.9, 180),
    # USB: the two resistors at the start of the pair, as asked by the maker.
    "R305": (143.0, 21.6, 180), "R306": (143.0, 23.7, 180),
    "C312": (141.5, 26.3, 0), "C313": (142.0, 31.0, 0), "C307": (127.0, 31.0, 180),
    # Debug socket and reset button on the side of pins 24 to 26.  Filters of the two thermistors at the converter, not at the
    # connector: the wire between them crosses the whole board.
    "J301": (141.6, 46.6, 90), "SW302": (150.5, 45.2, 270), "R303": (149.9, 39.4, 90), "C308": (124.8, 14.5, 0),
    "C439": (142.1, 28.6, 0), "C438": (146.2, 30.0, 0),
    # The digital-to-analogue converter stays at 2 mm from the crystal, for the way out of its pins.  FB301 is at the entry of
    # its supply plane.
    "U333": (122.1, 38.5, 0), "C347": (116.6, 41.0, 180), "FB301": (119.5, 21.6, 270), "C334": (142.6, 71.4, 90),
    # Capacitor of U28, against its supply pin.
    "C11": (138.05, 115.0, 180),
    # Crystal under pins 20 and 21, then C304 for the 1.1 V of pin 23.
    "Y301": (130.4, 37.7, 180), "C301": (133.25, 37.4, 270), "R304": (135.0, 36.9, 90), "C304": (136.9, 36.6, 270),
    "C302": (130.4, 41.0, 0), "R349": (139.8, 39.2, 0), "R347": (139.4, 41.6, 0), "R348": (134.4, 41.4, 0),
    "R350": (142.9, 41.3, 0), "C343": (128.5, 45.05, 270), "R353": (134.3, 44.1, 0),

    # --- Microphones: the corner opposite to the Peltier, the TEC and the converters ---
    "J451": (175.5, 117.0, 90), "J452": (175.5, 138.0, 90), "U451": (150.5, 128.0, 180),
    # Its inputs look at the connectors, its digital side at the processor.  Each supply pin has its capacitor in front of it.
    "C469": (157.5, 125.3, 0), "C468": (161.3, 124.6, 0), "C463": (157.3, 127.4, 0), "C464": (161.3, 129.3, 0),
    "C462": (157.5, 129.4, 0), "C465": (155.6, 123.0, 0), "C467": (151.5, 122.4, 0), "C466": (155.75, 120.9, 0),
    "R464": (145.4, 125.5, 90),
    # The four 1 nF against the interference of radio, then the resistor and the coupling capacitor of each wire.
    "C461": (153.0, 134.6, 270), "C460": (155.6, 134.6, 270), "C456": (158.2, 134.6, 270), "C455": (160.8, 134.6, 270),
    "R462": (153.0, 139.4, 90), "R461": (155.6, 139.4, 90), "C459": (152.2, 144.4, 90), "C458": (156.0, 144.4, 90),
    "R456": (164.6, 133.0, 180), "R455": (164.6, 135.4, 180), "C453": (165.4, 126.2, 270), "C454": (169.2, 126.2, 270),
    # Filtered 5 V of the microphones.
    "C451": (149.9, 112.0, 180), "C452": (160.9, 112.0, 180), "C457": (163.2, 146.0, 180),
    "R451": (149.2, 118.4, 0), "R452": (154.3, 118.4, 0), "R453": (164.0, 118.4, 0), "R458": (163.0, 152.6, 0),
    "R459": (171.2, 146.5, 90), "R454": (174.0, 109.7, 0), "R460": (175.2, 145.5, 90),
}

# Kept without parts, for the names of the wires beside the connectors: (x0, y0, x1, y1).
TEXT_ROOM = [(35.0, 150.8, 61.5, 155.0), (8.8, 28.0, 13.0, 41.4), (167.5, 111.4, 172.0, 122.8), (167.5, 132.4, 172.0, 143.8),
             (109.0, 98.0, 112.2, 109.0)]

# ------------------------------------------------------------------------------------------------ areas of the functions
# sheet of the schematic -> (name, x0, y0, x1, y1): the small parts of this sheet stay inside.
ZONES = {
    "Laser current source": ("source", 83.5, 129.0, 107.8, 159.0),
    "Laser supply": ("supply", 62.0, 76.0, 143.0, 129.0),
    "Laser temperature (TEC)": ("tec", 1.0, 84.0, 66.0, 159.0),
    "Laser supply converter": ("boost", 84.0, 72.0, 128.0, 104.0),
    "Power input and laser connector": ("power", 1.0, 44.0, 136.0, 84.0),
    "Laser key and hardware limits": ("key", 138.0, 80.0, 179.0, 106.0),
    "Processor and USB": ("processor", 92.0, 6.0, 157.0, 57.0),
    "Measurements, modulation and commands": ("converters", 92.0, 6.0, 157.0, 78.0),
    "Raspberry Pi and its supply": ("pi", 52.0, 1.0, 110.0, 46.0),
    "Gas cell temperature": ("cell", 1.0, 1.0, 54.0, 46.0),
    "Microphones": ("microphones", 144.0, 103.0, 179.0, 159.0),
}
# Parts drawn on a sheet but serving a connector or a circuit elsewhere: same format as ZONES.
OTHER_ZONES = {
    # The protection of the USB is useful only beside its connector.
    ("U303", "R307", "R308", "R309", "R310"): ("usb", 157.0, 66.0, 180.0, 86.0),
    # Voltage of the laser and supply of the RTD: beside the laser connector.
    ("JP5", "R69", "R70", "R71", "R72", "C86", "R116"): ("laser_plug", 7.0, 130.0, 68.0, 159.0),
    # Reading of the laser current: it takes the voltage of R23 and goes to the converters, so it stands between them.
    ("U21", "U28", "JP4", "R1", "R12", "R108", "R109", "C13", "C11", "C127"): ("readback", 119.5, 108.0, 143.0, 129.0),
    # Control of the relay of the TEC.
    ("Q1", "D2", "D3", "R45", "R46", "R65", "R4", "R73", "C60"): ("relay", 38.0, 60.0, 83.0, 108.0),
}
