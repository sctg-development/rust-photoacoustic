"""Copper drawn by rule on the Laser+Smart board: large currents, planes.  Data only, read by route_prepare.py.

The router is good at joining two pins with a track.  It knows nothing of 8.6 A, of the loop of a converter, nor of the
return of a current: these areas are therefore ours, and the router works around them.

Four layers: F (parts), In1 (ground, whole), In2 (supplies), B (signals, and the second half of the large currents).
Coordinates in millimetres from the top left corner of the board, as in placement.py.
"""


def box(x0, y0, x1, y1):
    """Rectangle, as a list of points."""
    # Clockwise, like all the areas written by hand below.
    return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]


# (net, layers, priority, points).  Where two areas overlap, the higher priority wins and the other goes around.
AREAS = [
    # ---- 12 V input, 8.6 A: connector, fuse, two transistors ----
    ("Net-(J7-Pin_3)", "F B", 20, box(9.2, 46.4, 22.6, 53.8)),
    ("12V_FUSED", "F B", 20, [(28.6, 46.2), (41.6, 46.2), (41.6, 53.6), (39.2, 53.6), (39.2, 58.6), (35.4, 58.6),
                              (35.4, 53.6), (28.6, 53.6)]),
    # An S between the two gates: 3 mm in its narrowest part.
    ("Net-(Q213-S)", "F B", 21, [(43.2, 46.1), (49.4, 46.1), (49.4, 50.8), (52.3, 50.8), (52.3, 53.5), (46.2, 53.5),
                                 (46.2, 49.0), (43.2, 49.0)]),
    ("+12V", "F", 15, [(54.6, 45.5), (81.0, 45.5), (81.0, 51.0), (64.0, 51.0), (64.0, 54.0), (54.6, 54.0)]),
    # Entry of the 5 V converter and fuse of the gas cell: 2.5 A each, taken from the plane by a group of vias.
    ("+12V", "F", 16, [(60.3, 5.6), (63.2, 5.6), (63.2, 7.7), (66.8, 7.7), (66.8, 9.6), (60.3, 9.6)]),
    ("+12V", "F", 16, box(18.8, 31.7, 24.4, 35.1)),
    ("+12V", "B", 15, [(54.6, 45.5), (81.0, 45.5), (81.0, 52.0), (64.0, 52.0), (64.0, 60.0), (54.0, 60.0),
                       (54.0, 67.0), (9.2, 67.0), (9.2, 59.8), (54.6, 59.8)]),
    # The plane of the 12 V reaches the four converters that take it.
    ("+12V", "In2", 5, [(1.0, 1.0), (93.0, 1.0), (93.0, 60.0), (110.0, 60.0), (110.0, 74.0), (95.0, 74.0),
                        (95.0, 101.5), (69.0, 101.5), (69.0, 82.0), (1.0, 82.0)]),

    # ---- Filter and relay of the TEC, 3 A ----
    ("Net-(D2-K)", "F", 15, [(57.0, 61.0), (80.5, 61.0), (80.5, 65.6), (70.2, 65.6), (70.2, 75.6), (57.0, 75.6)]),
    ("+12V_PUIS_TEC1", "In2", 5, [(1.0, 83.0), (68.0, 83.0), (68.0, 102.5), (83.0, 102.5), (83.0, 137.0), (1.0, 137.0)]),
    ("+12V_PUIS_TEC1", "F", 15, box(25.0, 116.8, 29.8, 124.6)),
    ("+12V_PUIS_TEC1", "F", 15, box(57.6, 113.6, 61.3, 124.6)),
    ("+12V_PUIS_TEC1", "F", 15, box(48.6, 84.4, 56.4, 92.0)),

    # ---- TEC bridge, 3 A at 227 kHz.  The two switched nodes stay small and on one layer: they radiate ----
    ("Net-(Q71-D)", "F", 16, box(25.8, 126.5, 40.2, 138.2)),
    ("Net-(Q81-D)", "F", 16, box(50.8, 126.5, 65.2, 138.2)),
    ("Net-(Q72-S)", "F", 16, [(33.5, 119.8), (53.0, 119.8), (53.0, 124.6), (50.3, 124.6), (50.3, 122.3), (36.0, 122.3),
                              (36.0, 124.6), (33.5, 124.6)]),
    ("TEC-", "F", 16, [(29.6, 144.2), (40.3, 144.2), (40.3, 147.2), (44.4, 147.2), (44.4, 150.0), (38.4, 150.0),
                       (38.4, 158.4), (34.4, 158.4), (34.4, 151.0), (29.6, 151.0)]),
    ("Net-(C17-Pad1)", "F", 16, [(51.6, 144.2), (62.2, 144.2), (62.2, 148.6), (57.3, 148.6), (57.3, 152.8),
                                 (54.8, 152.8), (54.8, 150.0), (47.5, 150.0), (47.5, 147.2), (51.6, 147.2)]),
    ("TEC+", "F", 16, [(60.9, 149.2), (63.4, 149.2), (63.4, 158.4), (57.9, 158.4), (57.9, 154.6), (60.9, 154.6)]),

    # ---- 15 V of the laser.  Loop of the converter: switched node, output, return, all on the top ----
    ("Net-(D211-A)", "F", 20, [(77.0, 84.0), (86.3, 78.8), (91.6, 78.8), (91.6, 84.0), (91.0, 84.0), (91.0, 86.35),
                               (88.2, 86.35), (84.0, 88.2), (77.0, 88.2)]),
    ("Net-(D211-K)", "F", 20, box(94.6, 78.8, 112.4, 83.3)),
    ("GND", "F", 20, box(95.0, 84.1, 109.4, 87.7)),
    ("GND", "F", 18, box(42.3, 112.6, 49.0, 116.6)),
    ("+12V", "F", 18, [(77.0, 93.0), (90.2, 93.0), (90.2, 101.0), (77.0, 101.0)]),
    ("+15V_LASER", "F", 18, box(113.8, 78.8, 120.5, 84.6)),
    ("+VLASER_01", "F", 16, [(84.2, 104.0), (88.0, 104.0), (88.0, 111.4), (77.6, 115.6), (77.6, 123.8), (73.4, 123.8),
                             (73.4, 108.4), (84.2, 108.4)]),

    # ---- Laser, 1.5 A: converter, choice of the supply, regulator, filter, fuse, relay, laser, relay, transistor ----
    ("+15V_LASER", "B", 16, box(112.9, 83.4, 116.4, 102.4)),
    ("Net-(JP25-C)", "B", 16, [(97.4, 111.8), (113.0, 111.8), (113.0, 102.8), (115.5, 102.8), (115.5, 114.2),
                               (99.8, 114.2), (99.8, 119.0), (97.4, 119.0)]),
    # A heat sink stands on the varnish of the board and has the voltage of its transistor: the copper under it is of the
    # same net, so a scratch in the varnish has no effect.  R23 has an insulated tab: no copper at all (see KEEP_OUT).
    ("Net-(U36-VO)", "F", 17, [(94.4, 104.8), (97.4, 104.8), (97.4, 115.0), (118.9, 115.0), (118.9, 128.7), (83.2, 128.7),
                               (83.2, 115.0), (94.4, 115.0)]),
    ("COURANT_LASER", "F", 17, box(108.1, 129.3, 143.9, 143.1)),
    ("COURANT_LASER", "B", 16, [(79.2, 153.6), (105.5, 153.6), (105.5, 134.6), (115.0, 134.6), (115.0, 138.8),
                                (127.0, 138.8), (127.0, 141.6), (109.0, 141.6), (109.0, 157.2), (79.2, 157.2)]),
    ("GENE_1", "F B", 22, box(127.4, 138.9, 130.0, 148.6)),
    ("Net-(FU1-Pad1)", "F", 17, box(69.2, 120.0, 71.4, 126.8)),
    ("Net-(FU1-Pad1)", "B", 16, [(69.2, 123.8), (71.8, 123.8), (71.8, 147.4), (75.2, 148.6), (75.2, 151.6), (72.4, 151.6),
                                 (69.2, 149.0)]),
    # Go and return of the laser, one over the other: their magnetic fields cancel, and the modulation radiates less.
    ("LASER1+", "B", 16, [(25.2, 152.8), (75.0, 152.8), (75.0, 156.4), (72.4, 156.4), (72.4, 155.2), (45.5, 155.2),
                          (45.5, 158.2), (42.9, 158.2), (42.9, 155.2), (25.2, 155.2)]),
    ("LASER1+", "F", 17, box(25.0, 152.4, 27.6, 156.8)),
    ("LASER1-", "In2", 10, [(29.4, 152.0), (50.5, 152.0), (50.5, 148.6), (82.2, 148.6), (82.2, 152.8), (53.1, 152.8),
                            (53.1, 158.2), (50.5, 158.2), (50.5, 155.0), (32.2, 155.0), (32.2, 158.4), (29.4, 158.4)]),
    ("LASER1-", "F", 17, box(29.4, 154.2, 32.0, 158.4)),
    # 5 V of the circuits: from the regulator to its capacitor, which stands on the plane.
    ("VCC", "B", 16, [(102.3, 68.6), (105.0, 68.6), (105.0, 69.4), (129.6, 69.4), (129.6, 64.6), (132.8, 64.6),
                      (132.8, 72.0), (102.3, 72.0)]),

    # ---- 5 V of the Raspberry Pi, 5 A ----
    ("Net-(U401-VIN)", "F", 18, [(54.6, 4.6), (59.0, 4.6), (59.0, 9.6), (57.8, 11.0), (57.8, 18.4), (60.9, 18.4),
                                 (60.9, 22.3), (57.4, 22.3), (57.4, 26.2), (66.8, 25.4), (66.8, 27.7), (70.0, 27.7),
                                 (70.0, 29.0), (54.6, 29.0)]),
    ("GND", "F", 18, [(57.8, 23.0), (64.8, 23.0), (66.0, 21.6), (66.0, 17.6), (70.2, 17.6), (70.2, 25.0), (57.8, 25.0)]),
    ("Net-(D401-K)", "F", 20, [(73.6, 17.4), (81.6, 17.4), (81.6, 25.6), (76.4, 25.6), (76.4, 27.4), (73.8, 27.4),
                               (73.8, 26.0), (72.4, 26.0), (72.4, 24.2), (73.6, 24.2)]),
    # The only way to pins 2 and 4 goes around the first hole.  On the outer layers the copper stops at 3 mm from the
    # centre of the hole, because of the metal spacer; the inner layer passes closer and carries the largest part.
    ("+5V_PI", "F B", 18, [(84.3, 11.2), (94.0, 11.2), (98.6, 7.4), (98.6, 0.7), (104.3, 0.7), (104.3, 7.4),
                           (97.0, 15.2), (93.2, 17.4), (93.2, 26.6), (88.7, 26.6), (88.7, 15.2), (84.3, 15.2)]),
    ("+5V_PI", "In2", 10, [(84.3, 11.2), (93.0, 11.2), (97.3, 6.4), (97.3, 0.7), (104.3, 0.7), (104.3, 7.4),
                           (97.0, 15.2), (93.2, 17.4), (93.2, 26.6), (88.7, 26.6), (88.7, 15.2), (84.3, 15.2)]),

    # ---- Gas cell: Peltier 2 A at 100 kHz, resistor 2.5 A ----
    ("Net-(D431-A)", "F", 16, [(27.8, 4.2), (40.3, 4.2), (40.3, 11.2), (36.2, 11.2), (36.2, 17.2), (32.9, 17.2),
                               (32.9, 13.6), (27.8, 13.6)]),
    ("Net-(D431-K)", "F", 16, [(39.8, 13.2), (44.9, 13.2), (44.9, 8.6), (50.2, 8.6), (50.2, 10.4), (46.7, 10.4),
                               (46.7, 15.2), (50.2, 15.2), (50.2, 17.4), (43.2, 17.4), (43.2, 25.0), (39.8, 25.0)]),
    ("Net-(D431-K)", "B", 16, [(5.4, 12.2), (45.0, 12.2), (45.0, 21.2), (37.0, 21.2), (37.0, 17.4), (32.4, 17.4),
                               (32.4, 22.0), (23.0, 27.4), (17.8, 27.4), (17.8, 20.3), (5.4, 20.3)]),
    ("Net-(D431-K)", "F", 16, box(18.3, 21.4, 23.0, 29.8)),
    ("Net-(J431-THERMOSTAT-Pad4)", "F", 16, [(11.0, 20.8), (13.7, 20.8), (16.9, 25.0), (16.9, 30.0), (14.3, 30.0),
                                             (14.3, 26.4), (11.0, 23.6)]),
    ("Net-(F431-Pad2)", "F", 16, [(5.4, 20.8), (8.2, 20.8), (8.2, 24.6), (10.5, 24.6), (13.9, 28.0), (13.9, 30.8),
                                  (16.7, 30.8), (16.7, 35.2), (13.6, 35.2), (11.4, 29.0), (8.0, 27.4), (5.4, 27.4)]),
    ("Net-(J431-PELTIER-)", "F", 16, [(10.9, 16.2), (13.9, 16.2), (16.6, 13.0), (16.6, 6.2), (20.4, 6.2), (20.4, 14.4),
                                      (15.8, 19.8), (10.9, 19.8)]),
    ("Net-(D432-A)", "In2", 10, [(10.9, 12.4), (15.5, 12.4), (18.5, 18.0), (36.2, 18.0), (36.2, 21.8), (17.0, 21.8),
                                 (13.5, 15.6), (10.9, 15.6)]),
    ("Net-(D432-A)", "F", 16, [(32.9, 18.4), (36.2, 18.4), (36.2, 27.5), (40.3, 27.5), (40.3, 34.6), (32.9, 34.6)]),

    # ---- Planes.  In1 is whole on purpose: every signal has its return under it ----
    ("GND", "In1", 0, None),
    ("GND", "F B", 0, None),
    ("VCC", "In2", 3, [(111.0, 58.0), (179.0, 58.0), (179.0, 159.0), (84.0, 159.0), (84.0, 102.5), (96.0, 102.5),
                       (96.0, 75.0), (111.0, 75.0)]),
    ("+3V3", "In2", 3, box(105.3, 1.0, 156.5, 57.0)),
    # Clean 3.3 V of the converters, behind FB301.  It surrounds them without going under the processor.
    ("+3V3A", "In2", 6, [(111.8, 21.8), (122.4, 21.8), (122.4, 32.3), (127.4, 32.3), (127.4, 42.8), (129.9, 42.8), (129.9, 46.6),
                         (143.6, 46.6), (143.6, 57.0), (151.0, 57.0), (151.0, 76.5), (140.6, 76.5), (140.6, 57.0),
                         (111.8, 57.0)]),
    # The rest of this layer is ground too: copper everywhere keeps the board flat, and spreads the heat.
    ("GND", "In2", 0, None),
]

# Groups of vias that join the layers of an area: (net, x0, y0, x1, y1, columns, rows).  One via of 0.3 mm carries about
# 1 A: there are always at least twice as many as the current needs.
VIAS = [
    ("12V_FUSED", 32.6, 47.0, 34.6, 52.8, 2, 5), ("Net-(Q213-S)", 46.9, 47.0, 48.6, 52.4, 3, 6),
    ("+12V", 60.6, 46.2, 63.6, 53.2, 4, 8), ("+12V", 80.1, 46.2, 80.1, 50.4, 1, 5),
    ("+12V", 62.6, 6.0, 62.6, 9.2, 1, 5), ("+12V", 63.4, 7.0, 63.4, 9.2, 1, 3), ("+12V", 21.8, 32.2, 23.8, 34.6, 3, 4),
    ("+12V", 85.2, 94.0, 86.8, 98.4, 3, 5), ("+12V", 77.6, 93.9, 83.5, 93.9, 6, 1),
    ("+12V_PUIS_TEC1", 25.6, 117.4, 26.8, 121.0, 2, 4), ("+12V_PUIS_TEC1", 58.2, 114.2, 58.2, 121.4, 1, 7),
    ("+12V_PUIS_TEC1", 49.4, 90.8, 55.6, 90.8, 6, 1),
    ("+5V_PI", 87.6, 14.4, 92.6, 14.4, 6, 1), ("+5V_PI", 88.8, 16.2, 92.6, 16.2, 5, 1), ("+5V_PI", 99.0, 5.6, 99.0, 7.8, 1, 3),
    # Gas cell, 4.5 A: the two feet of the coil of the Peltier, then its large capacitor.
    ("Net-(D431-K)", 43.4, 13.7, 44.4, 16.7, 2, 4), ("Net-(D431-K)", 42.6, 17.9, 42.6, 20.7, 1, 4),
    ("Net-(D431-K)", 40.4, 17.9, 40.4, 20.7, 1, 4),
    ("Net-(D431-K)", 19.0, 25.0, 22.2, 25.0, 5, 1), ("Net-(D432-A)", 33.4, 18.9, 35.7, 20.3, 4, 3),
    # Laser, 1.5 A at most: three vias are enough, and the area is small.
    ("+15V_LASER", 114.4, 84.0, 116.0, 84.0, 3, 1), ("Net-(FU1-Pad1)", 69.8, 124.4, 70.8, 126.2, 2, 3),
    ("LASER1+", 25.6, 153.4, 27.0, 153.4, 3, 1), ("LASER1-", 30.0, 157.6, 31.4, 157.6, 3, 1),
    # Returns to the ground plane of the three converters and of the TEC bridge.
    ("GND", 98.6, 87.0, 108.6, 87.0, 11, 1), ("GND", 66.8, 22.6, 69.4, 23.8, 4, 2), ("GND", 58.6, 23.3, 64.0, 23.3, 7, 1),
    ("GND", 42.8, 113.2, 48.6, 114.0, 8, 2),
]

# Tracks and vias of a place too narrow for the router: supplies of the RP2040 (U301), between its pins and its thermal pad.
# Its supply vias stand there, so all the room outside belongs to the signals.  Three pins side by side share one via.
# (net, layer, width, points) for a track, (net, x, y) for a via.
_CORE = "Net-(U301-VREG_VOUT)"
TRACKS = [
    # Pins 42, 43 and 44, then 48 and 49, 1, 10, 33 and 22.
    ("+3V3", "F", 0.2, [(137.0, 27.4), (136.6, 27.4), (136.28, 27.72)]), ("+3V3", "F", 0.2, [(136.6, 26.9), (136.6, 27.4)]),
    ("+3V3", "F", 0.2, [(136.2, 26.9), (136.2, 27.64), (136.28, 27.72)]),
    ("+3V3", "F", 0.2, [(134.6, 26.9), (134.6, 27.72)]), ("+3V3", "F", 0.2, [(134.2, 26.9), (134.2, 27.32), (134.6, 27.72)]),
    ("+3V3", "F", 0.2, [(131.0, 27.4), (131.4, 27.4), (131.72, 27.72)]), ("+3V3", "F", 0.2, [(131.0, 31.0), (131.72, 31.0)]),
    ("+3V3", "F", 0.2, [(137.0, 31.0), (136.28, 31.0)]), ("+3V3", "F", 0.2, [(134.2, 33.1), (134.2, 32.48), (134.0, 32.28)]),
    ("GND", "F", 0.2, [(133.0, 33.1), (133.05, 32.9), (133.05, 31.4)]),
    ("GND", "F", 0.5, [(42.4, 63.3), (42.4, 65.0)]),
    # Measure of the output by U213, no current: its neighbours close the way of pin 7 when they are drawn first.
    ("+12V", "F", 0.2, [(37.3, 62.1), (35.9, 62.1)]),
    # Three signals of U5 leave to the left at once: the supply of its pin 1 closed the way of pin 2.
    ("CONSIGNE{slash}CS_LAS", "F", 0.2, [(128.97, 84.39), (127.89, 84.39), (127.5, 84.0)]),
    ("CLK_LAS", "F", 0.2, [(128.97, 85.04), (126.7, 85.04)]),
    ("DIN_LAS", "F", 0.2, [(128.97, 85.69), (127.81, 85.69), (127.5, 86.0)]),
    # The filter of the heat-sink thermistor is in front of its pin.
    ("SINK_TEMP", "F", 0.2, [(137.44, 28.60), (141.15, 28.60)]),
    # 3.3 V of the microphone converter: its 10 uF is beside C465 and not on the left, where the audio signals close the way.
    ("+3V3", "F", 0.4, [(154.8, 120.9), (154.8, 123.0)]),
    ("ALIM_AOP_LASER", "F", 0.4, [(136.14, 116.4), (136.14, 115.96), (137.1, 115.0)]),
    # 1.1 V of the core: output on pin 45, used on pins 50 and 23.  It crosses under the chip, between the thermal vias.
    (_CORE, "F", 0.2, [(135.8, 26.9), (135.8, 27.42), (135.5, 27.72)]), (_CORE, "F", 0.2, [(133.8, 26.9), (133.8, 27.72)]),
    (_CORE, "F", 0.2, [(134.6, 33.1), (134.6, 32.48), (134.8, 32.28)]),
    (_CORE, "B", 0.3, [(135.5, 27.72), (135.5, 28.15), (135.2, 28.45), (134.0, 28.45), (133.8, 28.25), (133.8, 27.72)]),
    (_CORE, "B", 0.3, [(134.0, 28.45), (134.0, 31.2), (134.8, 32.0), (134.8, 32.28)]),
    # Its three capacitors.
    # C303, 1 uF, on the output; C305 on pin 50.  C304 is on the other side, near pin 23: the router joins it.
    (_CORE, "F", 0.2, [(135.8, 26.3), (135.8, 25.85), (136.2, 25.45), (136.2, 25.2), (136.6, 24.8), (137.5, 24.4)]),
    (_CORE, "F", 0.2, [(133.8, 26.3), (133.8, 25.2), (134.0, 25.0)]),
    # USB: the two capacitors close the way on the top, so the pair takes its vias at once, side by side.
    ("Net-(U301-USB_DP)", "F", 0.2, [(135.0, 26.3), (135.0, 25.0), (134.9, 24.9)]),
    ("Net-(U301-USB_DM)", "F", 0.2, [(135.4, 26.3), (135.4, 25.5), (135.6, 25.3), (135.6, 24.5)]),
]
# The last one is the ground of R233, on the 12 V of the bottom: 1 hole in an area of 45 mm.
SINGLE_VIAS = [("CONSIGNE{slash}CS_LAS", 127.5, 84.0), ("CLK_LAS", 126.7, 85.04), ("DIN_LAS", 127.5, 86.0),
               ("GND", 42.4, 65.0), ("+12V", 35.9, 62.1), ("Net-(U301-USB_DP)", 134.9, 24.9), ("Net-(U301-USB_DM)", 135.6, 24.5),
               ("+3V3", 136.28, 27.72), ("+3V3", 134.6, 27.72), ("+3V3", 131.72, 27.72), ("+3V3", 131.72, 31.0),
               ("+3V3", 136.28, 31.0), ("+3V3", 134.0, 32.28), (_CORE, 135.5, 27.72), (_CORE, 133.8, 27.72), (_CORE, 134.8, 32.28)]

# Way out of the signals of U301: pin -> place of its via.  0.4 mm between the pins and 0.75 mm needed between two vias:
# one pin out of three goes inwards, the others outwards 0.8 mm apart.  Left to the router, three pins out of forty stayed
# closed at each run, never the same ones.  The memory and the crystal leave on the top, without via.
ESCAPES = {
    "2": (129.55, 27.4), "3": (129.55, 28.2), "5": (129.55, 29.0), "7": (129.55, 29.8), "9": (129.55, 30.6),
    "11": (129.55, 31.4), "13": (129.55, 32.2), "14": (129.55, 33.0),
    "4": (131.72, 28.48), "6": (131.72, 29.24), "8": (131.72, 30.0), "12": (131.72, 31.75),
    "41": (138.45, 27.4), "37": (138.45, 29.4), "35": (138.45, 30.2), "34": (138.45, 31.0),
    "32": (138.45, 31.8), "30": (138.45, 32.6), "29": (138.45, 33.4),
    "40": (136.28, 28.48), "38": (136.28, 29.24), "36": (136.28, 30.0), "31": (136.28, 31.75),
    "15": (131.0, 34.45), "16": (131.8, 34.45), "18": (132.6, 34.45), "24": (135.0, 34.45), "26": (135.8, 34.45),
    "28": (136.6, 34.45), "17": (132.45, 32.28), "25": (135.55, 32.28), "27": (136.28, 32.5),
}

# Vias drawn before the router that it may leave without use: route_finish.py removes those.
SPARE_VIAS = [*ESCAPES.values(), (134.9, 24.9), (135.6, 24.5)]

# No copper of any kind on the top: the heat sink of R23, which has no voltage of its own.
KEEP_OUT = [box(108.1, 144.3, 122.0, 158.1), box(131.0, 144.3, 143.9, 158.1), box(122.0, 150.2, 131.0, 158.1)]
