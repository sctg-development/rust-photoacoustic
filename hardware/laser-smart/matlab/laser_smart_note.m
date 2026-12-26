%% Laser+Smart board: calculation note
% *Question.* Do the values of the board keep the laser, its temperature control and its supplies inside the limits of
% the data sheets, and is the laser current quiet enough for a photoacoustic measurement?
%
% *Method.* Each section gives a question, the inputs with their source, a closed formula, the result and a criterion.
% The values of the parts are read from the KiCad net list, so the note follows the schematic. Section 13 compares the results
% with the simulations of the folder |sim|. The script |check_note.py| calculates them again in Python, by other ways.
%
% *How to read the verdicts.* "met": the limit is respected. "NOT MET": a confirmed design problem, kept visible
% until the board is changed. Any other missed limit stops the calculation.
%
% *Status.* Everything here is *calculated*. No board exists yet: nothing has been measured.

%% 1. Inputs
% The folder of the board is written in one place only.
here = fileparts(mfilename("fullpath"));
if ~isfile(fullfile(here, "readBoard.m")), here = pwd; end   % the Live Editor may run a copy from another folder
netlist = fullfile(here, "..", "kicad", "laser_smart.net");
board = readBoard(netlist);
val = @(ref) board.value(ref);            % value of a part in ohm, farad or henry
par = @(varargin) 1 / sum(1 ./ [varargin{:}]);   % resistors in parallel

checks = table();                         % the criteria, filled by addCheck
out = struct();                           % the results given to check_note.py

Tair = 50;       % degC, air inside a closed analyser. Same assumption as sim/converters.py; to be measured
Vin  = 12;       % V, nominal supply, +/- 5 %
kT4  = 4 * 1.380649e-23 * 300;            % J, for the thermal noise of the resistors

%%
% Two lasers are used as examples, as in |sim/laser.py|. They are assumptions and not real products. The supply comes from
% |doc/test-procedure.md|: contents D (diode) and Q (quantum cascade laser, QCL).
lasers = table(["diode"; "QCL"], [0.1; 0.7], [0.03; 0.21], [1.2; 9], [2; 3], ["R100"; "R101"], ...
    'VariableNames', ["Laser" "Mean_A" "Modulation_A" "Threshold_V" "Series_ohm" "Range"]);
disp(lasers)
%%
% The modulation is 30 % of the mean current: the program refuses more (|MAX_DEPTH_PERCENT|), for the reasons of |doc/modulation.md|.

%% 2. 12 V input
% *Question.* Which voltages are accepted, and does the protection close before a part is destroyed?
%
% U213 (LTC4365) compares two taps of R231, R232, R233 with 0.5 V, +/- 1.5 %, with up to 32 mV of hysteresis (data sheet p. 4):
%
% $$V_{low}=0.5\,\frac{R_{231}+R_{232}+R_{233}}{R_{232}+R_{233}},\qquad V_{high}=0.5\,\frac{R_{231}+R_{232}+R_{233}}{R_{233}}$$
total = val("R231") + val("R232") + val("R233");
Vlow  = 0.5 * total / (val("R232") + val("R233"));
Vhigh = 0.5 * total / val("R233");
VstartMax = (0.5075 + 0.032) / 0.5 * Vlow;      % highest threshold and hysteresis
VlowMin   = 0.4925 * (1 + 0.999 * val("R231") / (1.01 * val("R232") + 1.001 * val("R233")));   % with the resistors
VhighMax  = 0.5075 / 0.5 * Vhigh;
VhighMin  = 0.4925 / 0.5 * Vhigh;
fprintf("Accepted: %.2f V to %.2f V. Closes between %.2f and %.2f V.\n", Vlow, Vhigh, VhighMin, VhighMax)
checks = addCheck(checks, "2.1", "Input switch closed at 12 V - 5 %", VstartMax, "<=", 0.95 * Vin, "V");
checks = addCheck(checks, "2.2", "No false trip at 12 V + 5 %", VhighMin, ">=", 1.05 * Vin, "V");
checks = addCheck(checks, "2.3", "Trip before the 14 V absolute limit of U9, U10", VhighMax, "<=", 14, "V");
%%
% U9 and U10 (LTC1693) are only specified up to 13.2 V (p. 2). Between 13.2 V and the trip they are not destroyed, but nothing is
% guaranteed.
checks = addCheck(checks, "2.4", "Trip before the 13.2 V operating limit of U9, U10", VhighMax, "<=", 13.2, "V", true);
%%
% *Fuse and transistors.* The table of |work/sheet_power.py| gives 8.6 A when everything is on: laser 1.7, TEC 1.5, cell
% 2.5, Raspberry Pi 2.4, rest 0.5 A. A fuse is normally loaded to 75 % at most (usual rule: to be confirmed on the sheet of the
% fuse that is bought). J8 has the same fuse: its load must be added.
Imax = 1.7 + 1.5 + 2.5 + 2.4 + 0.5;             % A
Pq213 = Imax^2 * 12e-3;                         % W; AOD4184A, highest resistance at 125 degC, p. 2
checks = addCheck(checks, "2.5", "Load of F211 (10 A)", 100 * Imax / 10, "<=", 75, "%", true);
%%
% *Start.* The gate current of U213 (30 uA at most) charges C226. The output follows, and charges C58, C59, and C4 through U4:
%
% $$I_{start}=(C_{58}+C_{59}+C_4)\,\frac{I_{gate}}{C_{226}}$$
Istart = (val("C58") + val("C59") + val("C4")) * 30e-6 / val("C226");
checks = addCheck(checks, "2.6", "Start current, board alone", Istart, "<=", 10, "A");

%% 3. 15 V converter of the laser (U211, TPS55340)
% *Question.* Does it start at 12 V, does it give 1.5 A, is it stable?
Vref = 1.229;  Vd = 0.45;  Iout = 1.5;          % V, V, A: p. 5; diode as in sim/switching.py; design load of sheet_boost.py
V15 = Vref * (1 + val("R214") / val("R215"));
f15 = 577e3 * 80e3 / val("R213");               % Hz, p. 5: 577 kHz with 80 kohm
%%
% *Start.* The enable pin has a rising threshold of 0.90 / 1.08 / 1.30 V, a falling one of 0.74 / 0.92 / 1.125 V, and an internal
% resistor of 400 to 1600 kohm to ground (p. 5). With resistors of 1 %:
%
% $$V_{start}=V_{EN}\left(1+\frac{R_{211}}{R_{212}\parallel R_{EN}}\right)$$
enable = @(v, top, bottom, inner) v * (1 + top / par(bottom, inner));
VstartTyp = enable(1.08, val("R211"), val("R212"), 950e3);
VstartWorst = enable(1.30, 1.01 * val("R211"), 0.99 * val("R212"), 400e3);
VstopLow = enable(0.74, 0.99 * val("R211"), 1.01 * val("R212"), 1600e3);
VstopWorst = enable(1.125, 1.01 * val("R211"), 0.99 * val("R212"), 400e3);
fprintf("Start: %.1f V typical, %.2f V worst case. Stop: %.1f to %.1f V.\n", VstartTyp, VstartWorst, VstopLow, VstopWorst)
checks = addCheck(checks, "3.1", "15 V converter starts at 12 V - 5 %", VstartWorst, "<=", 0.95 * Vin, "V");
checks = addCheck(checks, "3.1b", "15 V converter starts below the lowest input that U213 accepts", VstartWorst, "<=", VlowMin, "V");
checks = addCheck(checks, "3.1c", "Lowest stop, above the 2.9 V that U211 needs (p. 5)", VstopLow, ">=", 2.9, "V");
%%
% So the 15 V is present whenever the board has its 12 V. The first value of R211, 82 kohm, gave 12.4 V in the worst case: such a
% board would have had no 15 V, without any message. 62 kohm is the largest E24 value that respects 3.1b. Under 10 V, U213 cuts the whole
% board; the converter then only empties the capacitors. At its lowest stop and 1.5 A, the coil would still stay under the limit of 3.2:
Dstop = 1 - VstopLow / (V15 + Vd);
IpkStop = Iout / (1 - Dstop) + VstopLow * Dstop / (val("L211") * f15) / 2;
fprintf("Peak current of the coil at %.1f V: %.1f A.\n", VstopLow, IpkStop)
%%
% *Currents* at the lowest input voltage, with _L_ = L211:
%
% $$D=1-\frac{V_{in}}{V_{out}+V_D},\quad I_L=\frac{I_{out}}{1-D},\quad \Delta I=\frac{V_{in}D}{Lf},\quad I_{peak}=I_L+\frac{\Delta I}{2}$$
D15 = 1 - Vlow / (V15 + Vd);
IL15 = Iout / (1 - D15);
dI15 = Vlow * D15 / (val("L211") * f15);
Ipk15 = IL15 + dI15 / 2;
fprintf("Output %.2f V, %.0f kHz, D = %.2f, coil %.2f A, ripple %.2f A, peak %.2f A.\n", V15, f15/1e3, D15, IL15, dI15, Ipk15)
checks = addCheck(checks, "3.2", "Peak current of U211 (lowest limit, p. 5)", Ipk15, "<=", 5.25, "A");
%%
% *Ripple.* Between C215 to C217 (10 uF each, counted at half of their value because of the voltage and of the age) and the laser
% stand L212 and C220. The switching frequency is far above the modulation; only its size matters here.
Cfirst = 0.5 * (val("C215") + val("C216") + val("C217"));
ripple1 = Iout * D15 / (f15 * Cfirst);                                  % V peak to peak
w15 = 2 * pi * f15;
Zload = @(s) 1 ./ (s * 0.5 * val("C220") + 1 ./ (0.3 + 1 ./ (s * val("C221"))));    % C221 has about 0.3 ohm (assumed)
filter15 = abs(Zload(1i * w15) / (Zload(1i * w15) + 1i * w15 * val("L212")));
ripple2 = ripple1 * filter15;
fprintf("Ripple %.0f mV before the filter, %.1f mV after.\n", 1e3 * ripple1, 1e3 * ripple2)
checks = addCheck(checks, "3.3", "15 V ripple before U36", 1e3 * ripple2, "<=", 20, "mV");
%%
% *Loop.* Averaged model with current mode control. The internal slope _Se_ (equation 5, p. 11) is much larger than the image of
% the current _Sn_, so the simple formulas of the data sheet do not hold; its section 7.3.6 says so. The modulator is then
%
% $$F_m=\frac{f}{S_n+S_e},\qquad T(s)=H\,g_m Z_c(s)\,\frac{F_m\,G_{vd}(s)}{1+F_m R_i\,G_{id}(s)}$$
%
% _Gvd_ and _Gid_ are the usual responses of the output voltage and of the coil current to the duty cycle, written with the
% complete output network. The function |boostLoop| at the end of the note holds the equations.
freq = logspace(1, 5.3, 4000);
[fc15, pm15] = margins(freq, boostLoop(freq, val, Vlow, Iout, 0.5, 440e-6));
[fc15i, pm15i] = margins(freq, boostLoop(freq, val, Vlow, 0.5, 1.0, 440e-6));
fprintf("1.5 A, aged capacitors: %.1f kHz, %.0f degrees. 0.5 A, new ones: %.1f kHz, %.0f degrees.\n", ...
    fc15/1e3, pm15, fc15i/1e3, pm15i)
checks = addCheck(checks, "3.4", "Phase margin of the 15 V", min(pm15, pm15i), ">=", 45, "deg");

%% 4. 5 V converter of the Raspberry Pi (U401, TPS54531)
% *Question.* Same as above, for 3 A in normal use and 5 A at most.
V5 = 0.8 * (1 + val("R405") / val("R406"));
f5 = 570e3;                                     % Hz, fixed, 456 to 684 kHz (p. 5)
VinHigh = Vhigh;
D5v = (V5 + Vd) / (VinHigh + Vd);
dI5 = (VinHigh - V5) * D5v / (val("L402") * f5);
Ipk5 = 5 + dI5 / 2;
ripple5 = dI5 / (8 * f5 * 0.5 * (val("C408") + val("C409")));
fprintf("Output %.2f V, coil ripple %.2f A, peak %.2f A at 5 A, output ripple %.1f mV.\n", V5, dI5, Ipk5, 1e3 * ripple5)
checks = addCheck(checks, "4.1", "Peak current of U401 at 4 A (lowest limit, p. 5)", 4 + dI5 / 2, "<=", 5.5, "A");
checks = addCheck(checks, "4.2", "Peak current of U401 at 5 A (lowest limit, p. 5)", Ipk5, "<=", 5.5, "A", true);
%%
% *Loop.* Same method, with the 20 A/V of the data sheet. The internal slope is not published: 4.5 A/us was adjusted in
% |sim/converters.py| on the example that the maker measured. The Raspberry Pi adds its own capacitors, which slow the loop:
% the board alone is the worst case.
loop5 = buckLoop(freq, val, VinHigh, 0.5);
[fc5, pm5] = margins(freq, loop5);
[fc5n, pm5n] = margins(freq, buckLoop(freq, val, Vlow, 1.0));
fprintf("13.4 V, aged capacitors: %.1f kHz, %.0f degrees. 10 V, new ones: %.1f kHz, %.0f degrees.\n", fc5/1e3, pm5, fc5n/1e3, pm5n)
checks = addCheck(checks, "4.3", "Phase margin of the 5 V", min(pm5, pm5n), ">=", 45, "deg");

figure("Color", "w", "Position", [100 100 760 380])
loop15 = boostLoop(freq, val, Vlow, Iout, 0.5, 440e-6);
yyaxis left
semilogx(freq, 20*log10(abs(loop15)), "-", freq, 20*log10(abs(loop5)), "--", "LineWidth", 2)
ylabel("Gain (dB)"), ylim([-60 80])
yyaxis right
semilogx(freq, 180/pi*unwrap(angle(loop15)) + 180, "-", freq, 180/pi*unwrap(angle(loop5)) + 180, "--", "LineWidth", 2)
ylabel("Phase margin at this frequency (deg)"), ylim([-60 180])
grid on, xlim([10 2e5]), xlabel("Frequency (Hz)")
legend("15 V, 1.5 A", "5 V, without Raspberry Pi", "Location", "southwest")
title("Loops of the two converters, aged capacitors")

%% 5. Supply of the laser (U36, LM1084-ADJ)
% *Question.* Which voltages does SW1 give, and is the regulator used as its data sheet asks?
%
% $$V=1.25\left(1+R_{136}\left(\frac{1}{R_{137}}+\sum_{closed}\frac{1}{R_{20x}}\right)\right)$$
Vlas = @(refs) 1.25 * (1 + val("R136") * sum(1 ./ val(refs)));
Vd1 = Vlas(["R137" "R201"]);                               % switch 1: diode, content D
Vq  = Vlas(["R137" "R201" "R202" "R203" "R204"]);          % all closed: QCL
fprintf("All open %.2f V, switch 1 %.2f V, all closed %.2f V.\n", Vlas("R137"), Vd1, Vq)
lasers.Supply_V = [Vd1; Vq];
Vneed = lasers.Threshold_V + (lasers.Mean_A + lasers.Modulation_A) .* (lasers.Series_ohm + 1);   % 1 ohm: R23
%%
% What is left for Q2 and for the two relays at the highest current. The on resistance of the relays is unknown (data
% sheet not obtained).
headroom = lasers.Supply_V - Vneed;
fprintf("Left for Q2 and the relays: diode %.2f V, QCL %.2f V.\n", headroom)
checks = addCheck(checks, "5.1", "Voltage left for Q2 and the relays", min(headroom), ">=", 0.5, "V");
%%
% *Dropout.* U36 needs up to 1.5 V between its input and its output (p. 5); about 1.1 V is typical at 1 A (figure 5-1, p. 7).
drop = V15 - Vq;
checks = addCheck(checks, "5.2", "Dropout of U36, all switches closed", drop, ">=", 1.5, "V", true);
%%
% *Lowest load.* U36 needs 10 mA (p. 5). With all switches open and the laser off, only R137 draws a current. Every setting
% with one switch closed is above 13 mA.
ImOpen = 1e3 * 1.225 / (1.01 * val("R137"));
checks = addCheck(checks, "5.3", "Lowest load of U36, all switches open", ImOpen, ">=", 10, "mA", true);
%%
% *Output capacitor.* The LM1084 wants 10 uF tantalum or 50 uF aluminium at its output (p. 11) and the LT3080 2.2 uF (sheet of
% the LT3080-1, p. 1). On this board a coil stands between each regulator and its capacitor. The number of capacitors that
% touch the output pin is counted in the net list:
capsOn = @(pin) sum(startsWith(board.nets{board.pins(pin)}, "C"));
checks = addCheck(checks, "5.4", "Capacitors directly at the output of U36", capsOn("U36.2"), ">=", 1, "", true);
checks = addCheck(checks, "5.5", "Capacitors directly at the output of U23", capsOn("U23.1"), ">=", 1, "", true);
fL9 = 1 / (2*pi*sqrt(val("L9") * val("C90")));
ZL9 = 2*pi*500e3 * val("L9");             % the data sheet places the useful zero near 500 kHz
fprintf("L9 is %.0f ohm at 500 kHz: C90 is hidden from U36. L9 and C90 resonate at %.0f Hz.\n", ZL9, fL9)
%%
% The effect cannot be calculated without a model of the inside of the regulators: a risk of oscillation, to be measured. Two
% empty places for capacitors on the board would be enough.
%
% *Return diode.* Above 1000 uF the LM1084 asks for a diode from its output to its input (p. 12), in case the input is shorted:
% its own one holds 10 to 20 A for microseconds.
hasDiode = any(startsWith(board.nets{board.pins("U36.2")}, "D"));
IrevMax = Vq * sqrt(val("C90") / val("L9"));     % A, without any resistance: upper bound
fprintf("Energy in C90: %.2f J. Current through L9 into a short circuit: up to %.0f A.\n", 0.5 * val("C90") * Vq^2, IrevMax)
checks = addCheck(checks, "5.6", "Diode from output to input of U36", double(hasDiode), ">=", 1, "", true);

%% 6. Laser current source
% *Question.* Which current for which set-point, with which accuracy, and what stops the current when something fails?
%
% The amplifier U57 makes the voltage of R23 (1 ohm) equal to the one of its input. There, R24 brings the set-point, R25 the
% modulation, and R100 or R101 (jumper JP2) sets the range:
%
% $$G=\frac{1/R_{24}}{1/R_{24}+1/(R_{25}+R_{345}\parallel R_6)+1/R_{range}}\;\cdot\frac{1}{R_{23}}$$
Rs = par(val("R345"), val("R6"));
G = zeros(2, 1);
for k = 1:2
    G(k) = 1/val("R24") / (1/val("R24") + 1/(val("R25") + Rs) + 1/val(lasers.Range(k))) / val("R23");
end
fullScale = 5 * G;                        % A
step = 5 / 2^16 * G;                      % A
fprintf("Range %s: %.4f A/V, %.3f A at full scale, step %.1f uA.\n", [["low" "high"]; G'; fullScale'; 1e6*step'])
checks = addCheck(checks, "6.1", "Step of the set-point, relative to the mean current", 1e6 * max(step ./ lasers.Mean_A), "<=", 100, "ppm");
%%
% *Load of the DAC.* U5 (LTC2641) has no output amplifier: its output resistance is 6.2 kohm, +/- 20 % (p. 4). R5 (to ground)
% is connected to this output, before the follower U56. They form a divider:
%
% $$\epsilon=-\frac{R_{DAC}}{R_{DAC}+R_5}$$
Rdac = 6.2e3;
dacLoss = Rdac / (Rdac + val("R5"));
dacSpread = 0.2 * Rdac * val("R5") / (Rdac + val("R5"))^2;
fprintf("The mean current is %.2f %% too low (+/- %.2f %% from one DAC to another).\n", 100*dacLoss, 100*dacSpread)
checks = addCheck(checks, "6.2", "Error of the mean current by the load R5", 100 * dacLoss, "<=", 1, "%");
%%
% The original 120 kohm took 4.9 % of the current: safe for the laser, but its wavelength was wrong. R5 is now 10 Mohm. A correction in the
% program would have left +/- 0.9 % from one DAC to another, and a program and a board that must always be changed together. The hardware
% limit (6.5) does not depend on R5. The input current of U56 in R5 only matters when the DAC is not soldered; with the DAC it flows
% in 6.2 kohm:
Ibias = 100e-12;                                                % A, order of magnitude at 90 degC, p. 7 of the LTC2050HV
fprintf("Input current of U56: %.1f uV with the DAC, %.0f mV without it, that is %.2f mA in the QCL range.\n", ...
    1e6*Ibias*Rdac, 1e3*Ibias*val("R5"), 1e3*Ibias*val("R5")*G(2))
%%
% The program (|firmware/laser-smart-core/src/controller.rs|) now compares the steady current with the request within 1.5 % + 3 mA,
% instead of 10 % + 2 mA: from 90 mA, the former error would stop the laser. The worst sum of the tolerances of a good board is 0.8 % + 2.8 mA.
%
%
% *Reference of the DAC.* The reference must not be above the supply of U5 (p. 4), and never by more than 0.3 V (p. 2). The reference
% is 5.000 V; the supply is VCC, 4.8 to 5.2 V (L7805, p. 6).
refExcess = 5.0 - 4.8;
checks = addCheck(checks, "6.3", "Reference of U5 above its supply, worst case", refExcess, "<=", 0, "V", true);
%%
% The absolute limit of 0.3 V is respected in steady state. During the start both voltages follow the 12 V, which rises
% in about 45 ms: C4 needs less current than U4 can give, so it does not delay VCC by itself. The difference then depends on the
% two dropouts, and the one of U41 below 8 V is not specified: *doubt*, to be measured.
IchargeC4 = val("C4") * 30e-6 / val("C226");
fprintf("Current of C4 during the start: %.2f A; U4 can give 1 A or more.\n", IchargeC4)
%%
% *Stability.* Above 34 kHz, C8 closes the loop around U57 alone. The laser and Q2 are then outside of the loop, whose speed is the
% one of the amplifier (3 MHz, p. 3). Its second pole is not published: 6 MHz is an assumption of |sim/models.py|.
fT = 3e6;  fp2 = 6e6;
fcLoop = fzero(@(f) fT / f / sqrt(1 + (f/fp2)^2) - 1, [1e5 1e7]);
pmLoop = 90 - atand(fcLoop / fp2);
fprintf("Loop: %.1f MHz, %.0f degrees.\n", fcLoop/1e6, pmLoop)
checks = addCheck(checks, "6.4", "Phase margin of the current source", pmLoop, ">=", 45, "deg");
%%
% *Limit of the laser key.* The resistor R_LAS of the key gives the threshold of the comparator U221. R230 and the offset of the LM393
% (9 mV over the temperature, p. 8) move it:
Rlas = 23.7e3;                                                  % ohm, example of key
Ilim = 5 * val("R222") / (val("R221") + Rlas + val("R222")) / val("R23");
IlimShort = 5 * val("R222") / (val("R221") + val("R222")) / val("R23");
shift230 = 5 * val("R228") / (val("R230") + val("R228"));       % V
IlimHigh = Ilim * 1.01 + 0.009 - shift230;                      % 1 %: R23
fprintf("Limit %.3f A for %.1f kohm, %.2f A with a shorted key. R230 lowers it by %.0f mA.\n", ...
    Ilim, Rlas/1e3, IlimShort, 1e3*shift230)
checks = addCheck(checks, "6.5", "Limit in the worst case, above its nominal value", 100 * (IlimHigh/Ilim - 1), "<=", 5, "%");
%%
% *Shorted transistor.* The comparator switches Q2 off in microseconds. If Q2 itself is shorted, only the relays RL2 and RL3 can
% cut. Until then nothing but the resistances limits the current:
%
% $$I_{short}=\frac{V_{supply}-V_{threshold}}{R_{laser}+R_{23}}$$
Ishort = (lasers.Supply_V - lasers.Threshold_V) ./ (lasers.Series_ohm + val("R23"));
Ikey = 1.1 * (lasers.Mean_A + lasers.Modulation_A);             % key 10 % above the highest current in use
overload = Ishort ./ Ikey;
fprintf("%s: %.2f A, that is %.1f times the limit of its key.\n", [lasers.Laser'; Ishort'; overload'])
checks = addCheck(checks, "6.6", "Shorted Q2: current of the diode / limit of the key", overload(1), "<=", 1, "", true);
checks = addCheck(checks, "6.7", "Shorted Q2: current of the QCL / limit of the key", overload(2), "<=", 1, "", true);
%%
% This lasts until the relays open. Their opening time is a *doubt* (data sheet not obtained; about 0.1 ms is usual for such a part).
% The fuse FU1 is far too slow. The lowest suitable position of SW1 reduces the current.

%% 7. Modulation
% *Question.* Which amplitude, up to which frequency, with which harmonics?
%
% The audio DAC gives 2.1 V rms (PCM5100A). R345 and R6 divide it, then it follows the same path as the set-point:
VmodPeak = 2.1 * sqrt(2);
Imod = VmodPeak * val("R6") / (val("R6") + val("R345")) * G * val("R24") / (val("R25") + Rs);
fIn = 1 / (2*pi * Rs * val("C339"));
fprintf("Highest amplitude: %.1f mA (low range), %.1f mA (high range). Input filter: %.1f kHz.\n", 1e3*Imod, fIn/1e3)
% The largest need of the low range: 30 % of 250 mA, more than any diode known today.
checks = addCheck(checks, "7.1", "Amplitude for a diode, 30 % of 250 mA", 1e3 * Imod(1), ">=", 75, "mA");
r345 = [1e3 2.2e3 3.9e3 8.2e3 22e3]';
peak = zeros(numel(r345), 2);
for n = 1:numel(r345)
    rs = par(r345(n), val("R6"));
    for k = 1:2
        g = 1/val("R24") / (1/val("R24") + 1/(val("R25") + rs) + 1/val(lasers.Range(k)));
        peak(n, k) = 1e3 * VmodPeak * val("R6") / (val("R6") + r345(n)) * g * val("R24") / (val("R25") + rs);
    end
end
disp(array2table([r345 peak], 'VariableNames', ["R345_ohm" "Low_range_mA" "High_range_mA"]))
%%
% *Resonance.* C8 with R22 (time _t_ = 4.7 us), and R21 with the gate of Q2, form a second order. With _g_ the transconductance of Q2
% and _R_ the impedance of R23 in parallel with C40 (1 uF: it adds 8 % at 10 kHz):
%
% $$H(s)=\frac{R_{23}}{R}\cdot\frac{1+st}{1+st\left(1+\frac{1}{gR}\right)+s^2t\,B},\quad
% B=R_{21}\left[\frac{C_{gs}}{gR}+C_{gd}\left(1+\frac{1}{gR}+\frac{R_{laser}}{R}\right)\right]$$
%
% Q2 is a 300 A transistor used at 0.1 to 1 A, far below its threshold. There its current follows an exponential law, so
%
% $$g=I/V_e$$
%
% Figure 3 of its data sheet (p. 3) gives _Ve_: the current is divided by ten for 0.18 V at 25 degC and for 0.30 V at 175 degC. This is
% 78 and 130 mV. The capacitance is 2.1 nF at 1 V (figure 5) and more below: 2 to 9 nF is used, as in |sim/laser.py|.
Ve = [0.18 0.30] / log(10);               % V, at 25 and 175 degC
t22 = val("R22") * val("C8");
Cgs = 9.4e-9;                             % F, Ciss - Crss, p. 2
modFreq = [1e3 2e3 5e3 10e3 20e3];
f = logspace(2, 5, 600);
resp = @(f, k, ve, cgd) currentResponse(f, lasers.Mean_A(k) / ve, cgd, Cgs, t22, val, lasers.Series_ohm(k));
low = inf(2, numel(modFreq));  high = zeros(2, numel(modFreq));
for k = 1:2
    for ve = Ve
        for cgd = [2e-9 6e-9 9e-9]
            a = abs(resp(modFreq, k, ve, cgd));
            low(k, :) = min(low(k, :), a);  high(k, :) = max(high(k, :), a);
        end
    end
end
ranges = array2table([modFreq' low(1,:)' high(1,:)' low(2,:)' high(2,:)'], 'VariableNames', ...
    ["Frequency_Hz" "Diode_low" "Diode_high" "QCL_low" "QCL_high"]);
disp(ranges)
aQ = abs(resp(f, 2, Ve(1), 9e-9));
[peakQ, at] = max(aQ);
fprintf("QCL, 9 nF: %.2f times the wanted current at %.1f kHz.\n", peakQ, f(at)/1e3)
checks = addCheck(checks, "7.2", "Current / wanted current at 2 kHz", max(high(:, 2)), "<=", 1.05, "");
checks = addCheck(checks, "7.3", "Current / wanted current at 10 kHz", max(high(:, 4)), "<=", 1.05, "", true);
%%
% At 2 kHz every corner stays within 5 %. At 10 kHz the error is large: C8 went from 1 nF to 470 pF to lower the harmonics, and the
% resonance is now higher in frequency (about 12 to 16 kHz instead of 7 to 10) but also stronger.
% The program does not correct this: *the modulation must stay at 2 kHz or below*. Another reason concerns U56 and U57
% (LTC2050HV): they sample their input at 7.5 kHz (p. 3). A modulation close to 7.5 kHz, or whose harmonic falls there, gives a slow beat.
figure("Color", "w", "Position", [100 100 760 380])
% The simulation also contains the input filter, which lowers its points at 10 and 20 kHz.
simF = [1 2 5 10 20] * 1e3;  simD = [1.00 1.01 1.09 1.40 1.10];  simQ = [1.00 1.02 1.13 1.80 1.93];
semilogx(f, abs(resp(f, 1, Ve(1), 9e-9)), "-", f, aQ, "-", simF, simD, "o", simF, simQ, "s", "LineWidth", 2)
grid on, ylim([0 3.2]), xlabel("Modulation frequency (Hz)"), ylabel("Real current / wanted current")
legend("diode 100 mA, formula", "QCL 700 mA, formula", "diode, sim (highest)", "QCL, sim (highest)", "Location", "northwest")
title("Response of the laser current, Q2 with 9 nF")
%%
% *Harmonics.* The amplifier corrects the gate voltage of Q2 with a delay. The error is the derivative of this voltage:
%
% $$i(t)=I_{wanted}(t)-\frac{t}{R}\,\frac{d}{dt}V_e\ln i(t)$$
%
% The second harmonic matters most: a detection at twice the modulation frequency reads it as gas. The current is calculated over
% several periods, then its harmonics.
f0 = 2e3;
thd = zeros(2, 2);
for k = 1:2
    for n = 1:2
        thd(k, n) = distortion(lasers.Mean_A(k), lasers.Modulation_A(k), f0, Ve(n), t22, val("R23"));
    end
end
fprintf("Distortion at 2 kHz: diode %.1f to %.1f %%, QCL %.1f to %.1f %%.\n", 100 * thd')
checks = addCheck(checks, "7.4", "Distortion at 2 kHz, QCL, cold Q2", 100 * thd(2, 1), "<=", 2, "%");
checks = addCheck(checks, "7.5", "Distortion at 2 kHz, diode modulated at 30 %, cold Q2", 100 * thd(1, 1), "<=", 2, "%");

%% 8. Temperature control of the laser (TEC)
% *Question.* Is the current smooth, is the dead time long enough, and what is the smallest temperature step?
%
% Frequency and dead time come from U11 (LTC1923) with R28 and C28, by the rules written in |work/sheet_tec.py|:
fTec = 750e6 / (val("R28")/1e3 * val("C28")*1e12);              % Hz
dead = 5.75e-12 * val("R28") + 35e-9;                           % s
offTime = 55e-9 + 30e-9;                                        % s, AOD4185, p. 2, typical
fprintf("%.0f kHz, dead time %.0f ns.\n", fTec/1e3, 1e9*dead)
checks = addCheck(checks, "8.1", "Dead time / turn-off time of Q71", dead / offTime, ">=", 1.5, "");
%%
% *Ripple.* Each side has a coil (10 uH) and a capacitor (10 uF). The two sides move in opposite directions, so their ripples add.
% For a TEC of 2 ohm at 3 A (6 V, assumption of |sim/tec.py|), the duty cycle is 0.75:
%
% $$\Delta I_L=\frac{V D(1-D)}{L f},\quad \Delta V=\frac{\Delta I_L}{8 f C},\quad \Delta I_{TEC}=\frac{2\,\Delta V}{R_{TEC}+R_{59}}$$
Itec = 3;  Rtec = 2;  Dtec = 0.5 + Itec * Rtec / Vin / 2;
dItec = Vin * Dtec * (1 - Dtec) / (val("L2") * fTec);
ripTec = 2 * dItec / (8 * fTec * val("C17")) / (Rtec + val("R59"));
fprintf("Coil ripple %.2f A, TEC ripple %.0f mA.\n", dItec, 1e3*ripTec)
checks = addCheck(checks, "8.2", "Ripple of the TEC current / 3 A", 100 * ripTec / Itec, "<=", 10, "%");
%%
% *Losses* of the four transistors: resistance at 125 degC, body diodes during the dead time (0.75 V, assumed), and one hard switching for
% each side.
Pcond = Itec^2 * (23e-3 + 12e-3);
Pdead = 2 * 2 * dead * fTec * 0.75 * Itec;
Psw = 2 * 0.5 * Vin * Itec * (20e-9 + 30e-9) * fTec;
Pbridge = Pcond + Pdead + Psw;
fprintf("Conduction %.2f W, dead time %.2f W, switching %.2f W: %.2f W in all.\n", Pcond, Pdead, Psw, Pbridge)
%%
% *Temperature step.* The thermistor (10 kohm, beta 3950: |doc/test-procedure.md|) and R38 divide 2.5 V. U1 gives the wanted voltage in
% steps of 38 uV. The offset of U12 (10 uV, LTC2053) is a constant error.
T25 = 298.15;
sens = 2.5 * 3950 / (4 * T25^2);          % V/K at 25 degC, where both resistances are equal
stepK = 2.5 / 2^16 / sens;
offsetK = 10e-6 / sens;
fprintf("%.1f mV/K: step %.1f mK, offset %.1f mK.\n", 1e3*sens, 1e3*stepK, 1e3*offsetK)
checks = addCheck(checks, "8.3", "Temperature step", 1e3 * stepK, "<=", 10, "mK");
%%
% *Current limit.* U11 compares the voltage of R33 // R64 with 15 % of the voltage of R63, and with 145 mV at most (p. 3):
Rsense = par(val("R33"), val("R64"));
ItecMax = min(0.15 * 2.5 * val("R63") / (val("R62") + val("R63")), 0.145) / Rsense;
fprintf("Limit without a resistor in the key: %.1f A.\n", ItecMax)
checks = addCheck(checks, "8.4", "TEC current with a shorted key / 10 A of L2", ItecMax / 10, "<=", 1, "");

%% 9. Heat
% *Question.* How hot does each part get in a box at 50 degC?
%
% $$T_J=T_{air}+R_{\theta JA}\,P$$
%
% The thermal resistances of the data sheets hold for their test board: the real ones depend on a copper that is not drawn yet.
% *U401*, with the formulas of its data sheet (p. 18) and 0.12 ohm (0.08 typical, hot):
Pbuck = @(i, r) i.^2 * r * V5 / Vin + 0.5e-9 * Vin^2 * i * f5 + 22.8e-9 * f5 + 0.11e-3 * Vin;
Tbuck = Tair + 55 * Pbuck([3 4 5], 0.12);
fprintf("U401: %.0f, %.0f, %.0f degC at 3, 4, 5 A. With 0.15 ohm (maximum) at 5 A: %.0f degC.\n", Tbuck, Tair + 55 * Pbuck(5, 0.15))
%%
% The data sheet allows 150 degC. The project keeps 25 degC of margin, hence 125 degC.
checks = addCheck(checks, "9.1", "U401 at 3 A", Tbuck(1), "<=", 125, "degC");
checks = addCheck(checks, "9.2", "U401 at 5 A", Tbuck(3), "<=", 125, "degC", true);
%%
% *U211*: resistance (0.11 ohm, maximum) and switching. The edges, 10 ns each, are an assumption: the data sheet does not give them.
P211 = IL15^2 * D15 * 0.11 + 0.5 * (V15 + Vd) * IL15 * 20e-9 * f15;
%%
% *U4 (L7805)* carries the processor and the converters (0.7 W, from |work/sheet_power.py|, so 0.1 A) and also the laser when JP25 is on 5 V, with
% the current of R136.
Iadj = (lasers.Supply_V - 1.25) / val("R136");                  % A, current of R136
I4 = 0.1 + 0.3 + Iadj(1);                                       % 0.3 A: strongest diode of sheet_power.py
P4 = (Vin - 5) * I4;
T4bare = Tair + 50 * P4;                                        % 50 K/W, TO-220 without heat sink, p. 4
fprintf("U4: %.1f W, %.0f degC without heat sink. It needs a heat sink of %.0f K/W or less.\n", P4, T4bare, (125 - Tair)/P4 - 5 - 0.5)
%%
% The heat sink is named in the net list: Fischer Elektronik SK 104 25,4 STS, 14 K/W (catalogue, p. A 106), 34.9 x 12.7 x 25.4 mm, for a
% TO-220 with an M3 screw. The tab of U4 is at ground, so no insulator is needed; 5 K/W junction to case (p. 4), 0.5 K/W for the grease (assumed).
assert(contains(fileread(netlist), "SK 104 25,4 STS"), "The heat sink of U4 has changed: update its thermal resistance")
T4 = Tair + (5 + 0.5 + 14) * P4;
checks = addCheck(checks, "9.3", "U4 with its heat sink, diode of 0.3 A", T4, "<=", 125, "degC");
%%
% The catalogue does not say for which power the 14 K/W hold. The margin allows 20 K/W. The air must be able to rise along the fins.
%
% *U36, Q2 and R23* share what the laser does not use:
I = lasers.Mean_A;
P36 = ([5; V15] - lasers.Supply_V) .* (I + Iadj);
Pq2 = (lasers.Supply_V - lasers.Threshold_V - I .* (lasers.Series_ohm + val("R23"))) .* I;
P23 = I.^2 * val("R23");
disp(table(lasers.Laser, P36, Pq2, P23, 'VariableNames', ["Laser" "U36_W" "Q2_W" "R23_W"]))
%%
% A wrong position of JP25 or SW1 changes these figures completely. Worst case: 15 V at the input, all switches open, 1 A:
P36bad = (V15 - Vlas("R137")) * 1;
Rhs = (125 - Tair) / P36(2) - 2.7 - 0.5;                        % 2.7 K/W: junction to case, p. 5; 0.5: insulator (assumed)
RhsQ2 = (150 - Tair) / Pq2(2) - 0.4 - 0.5;                      % 0.4 K/W, p. 2; 25 degC below its limit of 175
fprintf("Heat sinks for the QCL: %.0f K/W for U36, %.0f K/W for Q2.\n", Rhs, RhsQ2)
fprintf("Wrong setting: %.0f W in U36. Only its own thermal protection stops it.\n", P36bad)
%%
% *Other parts.* Diodes: 0.55 V (p. 2), 50 K/W. D401 conducts while U401 is open. For the transistors, 55 K/W (maximum of the AOD4184A).
% The heat of the bridge is counted as shared equally between its four transistors.
parts = ["U211" "D211" "U401 at 3 A" "D401 at 3 A" "Q213" "Q71..Q82" "U9, U10" "D431 (cell)" "Q431 (cell)" "U4, heat sink" "Q2, bare (QCL)"]';
Dcell = 0.5;  Icell = 2.5;                                      % A, Peltier; duty cycle assumed
Pdrv = (27e-9 + 42e-9) * Vin * fTec;                            % W, gate charges, p. 2 of both transistors
watts = [P211; 0.55*Iout; Pbuck(3, 0.12); 0.55*3*(1 - V5/VinHigh); Pq213; Pbridge/4; Pdrv; 0.55*Icell*(1-Dcell); ...
         Icell^2*9.5e-3*1.7; P4; Pq2(2)];
rth = [43.3; 50; 55; 50; 55; 55; 135; 50; 55; 19.5; 62];
limit = [125; 125; 125; 125; 150; 150; 125; 125; 150; 125; 150];
Tj = Tair + rth .* watts;
heat = table(parts, watts, rth, Tj, limit, limit - Tj, 'VariableNames', ["Part" "Heat_W" "Rth_K_per_W" "Junction_C" "Limit_C" "Margin_K"]);
disp(sortrows(heat, "Margin_K"))
soldered = heat(1:9, :);                                        % U4 is judged above; Q2 has a heat sink
checks = addCheck(checks, "9.4", "Lowest margin of the soldered parts", min(soldered.Margin_K), ">=", 10, "K");

figure("Color", "w", "Position", [100 100 760 400])
[~, order] = sort(Tj);
barh(categorical(parts(order), parts(order)), [Tair * ones(size(Tj)), Tj(order) - Tair], "stacked")
xline(125, "--", "125 °C", "LineWidth", 1.5)
xlabel("Junction temperature (°C)"), grid on
legend("air of the box", "own heat", "Location", "southeast"), title("Junction temperatures, box at 50 °C")

%% 10. Noise of the laser current
% *Question.* How large is the noise of the light near the modulation frequency, and which part makes it?
%
% Each source is brought to R23 (1 V is 1 A), at 2 kHz. The sources are independent, so their squares add.
%
% * Reference U41: 22 nV/sqrt(Hz) with C7 = 1 uF (MAX6350, curve p. 6), in proportion to the set-point.
% * DAC U5: 10 nV/sqrt(Hz) (p. 4).
% * Audio DAC U333: signal to noise ratio 100 dB in 20 kHz (PCM5100A, p. 8), taken as flat: 148 nV/sqrt(Hz).
% * Amplifiers U56, U57: the data sheet only gives 1.5 uV peak to peak below 10 Hz (p. 3). Divided by 6.6 and by the square root of 10 Hz: 72
%   nV/sqrt(Hz). This is taken as flat up to 2 kHz: *doubt*, it is the largest source.
% * Resistors: thermal noise.
% * Regulator U36: 0.003 % of its voltage in 10 kHz (p. 5), through L9 and C90, then through the capacitance of Q2.
fn = 2e3;  wn = 2*pi*fn;
eAmp = 1.5e-6 / 6.6 / sqrt(10);
ePcm = 2.1 * 10^(-100/20) / sqrt(20e3);
Zc = 0.03 + 1/(1i*wn*val("C90"));                               % 0.03 ohm: as in sim/supply.py, assumed
filt = abs(Zc / (Zc + 1i*wn*val("L9")));
couple = wn^2 * t22 * val("R21") * 6e-9;                        % supply of the laser -> current, for 6 nF
sources = ["reference" "set-point DAC" "audio DAC" "amplifier U56" "amplifier U57" "resistors" "regulator U36"];
noise = zeros(2, numel(sources));
for k = 1:2
    gain = G(k) * (1 - dacLoss);
    code = lasers.Mean_A(k) / fullScale(k);
    Rnode = par(val("R24"), val("R25") + Rs, val(lasers.Range(k)));
    thermal = sqrt(kT4 * (G(k)^2 * (val("R2") + val("R3")) + Rnode + val("R22") + val("R23")));
    noise(k, :) = [22e-9*code*gain, 10e-9*gain, ePcm * Imod(k)/VmodPeak, eAmp*G(k), eAmp, thermal, ...
                   3e-5 * lasers.Supply_V(k) / sqrt(1e4) * filt * couple];
end
totalNoise = sqrt(sum(noise.^2, 2));                            % A/sqrt(Hz)
relative = totalNoise ./ lasers.Mean_A;
rin = 20 * log10(relative);
disp(array2table(round(1e9 * noise', 2), 'VariableNames', ["Diode_nA" "QCL_nA"], 'RowNames', sources))
fprintf("%s: %.0f nA/sqrt(Hz), relative noise %.0f dB/Hz.\n", [lasers.Laser'; 1e9*totalNoise'; rin'])
%%
% *From current to light.* Above its threshold a laser gives a light proportional to _I - Ith_, so the relative intensity noise (RIN) is
%
% $$RIN=20\log_{10}\frac{i_n}{I-I_{th}}$$
%
% The threshold belongs to the laser and is not known here: *doubt*. The table gives RIN for several thresholds.
ratio = [0 0.3 0.5 0.8];
disp(array2table([ratio' (rin' - 20*log10(1 - ratio'))], 'VariableNames', ["Threshold_over_I" "Diode_dB_Hz" "QCL_dB_Hz"]))
%%
% *Criterion.* A photoacoustic signal is proportional to the light. In a detection 1 Hz wide, the noise of the current must stay below 10 ppm,
% so that it does not limit a measurement at 1 % of the full signal with a reserve of 1000.
checks = addCheck(checks, "10.1", "Current noise in 1 Hz at 2 kHz", 1e6 * max(relative), "<=", 10, "ppm");
%%
% *Converter ripple.* The modulated laser moves the 15 V by 103 mV at the modulation frequency (|sim/converters.py|): averaging does not remove
% it. U36 has no capacitor on its ADJ pin, so its rejection of 60 dB near 2 kHz (figure 5-4) loses the factor V/1.25 (p. 9).
reject = 10^(-60/20) * Vq / 1.25;
coherent = 0.103 * reject * filt * couple;
fprintf("Error of the QCL current at 2 kHz: %.0f nA, %.2f ppm of the modulation.\n", 1e9*coherent, 1e6*coherent/lasers.Modulation_A(2))
% This is not a noise: it follows the modulation exactly, so it only changes its amplitude, like an error of R23 (1 %). The criterion is a
% tenth of this tolerance.
checks = addCheck(checks, "10.2", "Effect of the 15 V on the modulation", 100 * coherent / lasers.Modulation_A(2), "<=", 0.1, "%");

figure("Color", "w", "Position", [100 100 760 380])
barh(categorical(sources, fliplr(sources)), 1e9 * noise')
xlabel("Noise at 2 kHz (nA/\surdHz)"), grid on
legend("diode 100 mA", "QCL 700 mA", "Location", "southeast"), title("Where the noise of the laser current comes from")

%% 11. Microphones
% *Question.* Does the electronics add noise to the microphones?
%
% EM172 (p. 1): 39.8 mV/Pa, signal to noise ratio 80 dB at 1 Pa. PCM1865 (p. 13): 90 dB at a gain of 32 dB, whose full scale is 4.2 V rms / 40.
% R456 (2.4 kohm) adds its thermal noise. Everything in 20 kHz.
eMic = 39.8e-3 * 10^(-80/20);
eAdc = 4.2 / 10^(32/20) * 10^(-90/20);
eRes = sqrt(kT4 * val("R456") * 20e3);
eSum = sqrt(eMic^2 + eAdc^2 + eRes^2);
loss = 20 * log10(eSum / eMic);
fprintf("Microphone %.1f uV, converter %.1f uV, R456 %.1f uV: %.1f uV, so %.1f dB lost. In 1 Hz: %.2f uPa.\n", ...
    1e6*[eMic eAdc eRes eSum], loss, 1e6 * eSum / sqrt(20e3) / 39.8e-3)
checks = addCheck(checks, "11.1", "Noise added to the one of the microphone", loss, "<=", 3, "dB");
%%
% *Disturbance by the laser.* A diode fed by VCC pulls its modulation out of C4 (0.03 ohm, assumed). R451 with C451, then R452 with C452, filter
% this voltage before the microphones. It must be below the noise in 1 Hz, because averaging does not remove it.
wm = 2*pi*2e3;
vVcc = lasers.Modulation_A(1) * abs(0.03 + 1/(1i*wm*val("C4")));
vMic = vVcc / (wm * val("R451") * val("C451")) / (wm * val("R452") * val("C452"));
fprintf("VCC moves by %.1f mV, the microphone supply by %.0f nV.\n", 1e3*vVcc, 1e9*vMic)
checks = addCheck(checks, "11.2", "Supply disturbance / noise in 1 Hz", vMic / (eSum / sqrt(20e3)), "<=", 1, "");

%% 12. Gas cell
% *Question.* Are the Peltier current and the fuse right?
%
% The PWM works at 100 kHz (|work/sheet_cell.py|). L432, C434 and C435 smooth it; worst case at a duty cycle of 0.5:
dIcell = Vin * 0.25 / (val("L432") * 100e3);
dVcell = dIcell / (8 * 100e3 * 0.5 * (val("C434") + val("C435")));
fprintf("Coil ripple %.2f A, voltage ripple %.0f mV with aged capacitors.\n", dIcell, 1e3*dVcell)
checks = addCheck(checks, "12.1", "Voltage ripple of the Peltier / 12 V", 100 * dVcell / Vin, "<=", 5, "%");
checks = addCheck(checks, "12.2", "Load of F431 (4 A) by the 30 W heater", 100 * 30 / Vin / 4, "<=", 75, "%");
%%
% *Heating time.* It depends on the mass of the cell, which is not known: *doubt*. For 1 kg of steel (460 J/(kg K), example) and
% without losses:
slope = 30 / 460 * 60;                    % K per minute
fprintf("1 kg of steel: %.1f K per minute, so %.0f minutes from 20 to 50 degC.\n", slope, 30 / slope)
%%
% The protection against overheating is described in |doc/gas-cell-safety.md|: this note does not judge it.

%% 13. Comparison with the simulations
% Results of the four programs of |sim|, run on 26 December 2026 with the same net list.
% The simulation works at 25 degC and contains the input filter. The response at 10 kHz is therefore calculated again with both, and with the
% transconductance _g_ of the simulated transistor (1.29 and 8.6 A/V, for 1.28 and 9 on the curve of the data sheet).
simG = [1.29 8.6];  sameG = zeros(2, 1);
for k = 1:2
    trial = @(cgd) abs(currentResponse(1e4, simG(k), cgd, Cgs, t22, val, lasers.Series_ohm(k)));
    sameG(k) = max(arrayfun(trial, 2e-9:0.5e-9:9e-9)) / abs(1 + 1i*1e4/fIn);
end
names = ["12 V: lowest accepted (V)"; "12 V: highest accepted (V)"; "Start current (A)"; "15 V loop, 1.5 A, aged (kHz)"; ...
    "15 V loop, margin (deg)"; "5 V loop, 4 A, aged (kHz)"; "5 V loop, margin (deg)"; "Current loop, margin (deg)"; ...
    "Modulation, low range (mA)"; "Modulation, high range (mA)"; "Diode at 10 kHz, highest, 25 degC"; "QCL at 10 kHz, highest, 25 degC"; ...
    "Mean current / asked, by R5"; ...
    "Diode, distortion at 2 kHz (%)"; "QCL, distortion at 2 kHz (%)"; ...
    "TEC ripple (mA)"; "TEC bridge losses (W)"; "U401 heating at 5 A (K)"];
note = [Vlow; Vhigh; Istart; fc15/1e3; pm15; fc5/1e3; pm5; pmLoop; 1e3*Imod; sameG; ...
    1 - dacLoss; 100*thd(:,1); ...
    1e3*ripTec; Pbridge; Tbuck(3) - Tair];
simu = [10.01; 13.42; 1.4; 3.0; 133; 28.1; 52; 60; 88; 290; 1.40; 1.80; 0.9994; 0.79; 0.25; 43; 1.10; 82];
compare = table(names, note, simu, 100*(note./simu - 1), 'VariableNames', ["Quantity" "Note" "Simulation" "Gap_percent"]);
disp(compare)
%%
% *Explanation of the gaps above 15 %.*
%
% * Start current: the simulation leaves out C4, which charges through U4 at the same time.
% * 10 kHz: the formula takes 9 nF between drain and gate of Q2 at any voltage. The simulation gives less near the resonance; the
%   formula is on the safe side. Probable, not proven: only a measurement will tell.
% * QCL, distortion: the formula keeps the capacitance of Q2 constant. In the simulation it varies with the voltage, which is low here.
%   This explanation is probable, not proven.
% * TEC ripple: the formula takes ideal edges and no loss, so it gives an upper bound. The gap is on the safe side and not fully explained.
%
% The first model of Q2 had a transconductance of 3.7 A/V at 0.1 A and underestimated the distortion of the diode by three.
% It now follows the data sheet. The simulated trip of the laser key, with C227 (1 nF): 0.73 A at most for a limit of
% 0.51 A, back under the limit after 7 us.

%% 14. Result
% The criteria that are *not met*. They are confirmed by calculation and wait for a decision on the design:
bad = checks(checks.Verdict == "NOT MET", 1:5);
disp(bad)
fprintf("%d criteria: %d met, %d not met.\n", height(checks), sum(checks.Verdict == "met"), height(bad))
%%
% The criteria that are met:
disp(checks(checks.Verdict == "met", 1:5))
%%
% *Doubts*, to be closed by a document or by a measurement:
%
% # Relays RL2, RL3 and sense resistor R23: data sheets not obtained. On resistance, opening time, thermal resistance are unknown.
% # Heat sinks of U36, Q2 and R23: no part is chosen. The one of U4 takes 35 x 13 mm on the board: the placement is not drawn yet.
% # Temperature of the box: 50 degC is an assumption.
% # Noise of U56 and U57 at 2 kHz: extrapolated from the noise below 10 Hz.
% # Series resistance of the large capacitors (0.03 and 0.3 ohm), second pole of U57, slope of U401: assumptions of the simulations.
% # Threshold and slope of the lasers: needed to turn the current noise into light noise.
% # U23: only the sheet of the LT3080-1 was read, not the one of the LT3080.
% # Voltage of the reference of U5 against its supply during the start.
%
% *Limits.* This note does not cover the layout, the radiated interference, the tolerance of every part, or the temperature loop with its
% real load.

%%
% Results for the independent check in Python (|check_note.py|).
out.Vlow = Vlow;  out.Vhigh = Vhigh;  out.VstartWorst = VstartWorst;  out.V15 = V15;  out.Ipk15 = Ipk15;
out.ripple2 = ripple2;  out.fc15 = fc15;  out.pm15 = pm15;  out.V5 = V5;  out.Ipk5 = Ipk5;  out.fc5 = fc5;  out.pm5 = pm5;
out.VlaserDiode = Vd1;  out.VlaserQcl = Vq;  out.gainLow = G(1);  out.gainHigh = G(2);  out.dacLoss = dacLoss;
out.Ilim = Ilim;  out.IshortDiode = Ishort(1);  out.IshortQcl = Ishort(2);  out.ImodLow = Imod(1);  out.ImodHigh = Imod(2);
out.diode10k = high(1, 4);  out.qcl10k = high(2, 4);  out.thdDiode = thd(1, 1);  out.thdQcl = thd(2, 1);
out.pmLoop = pmLoop;  out.fTec = fTec;  out.dead = dead;  out.ripTec = ripTec;  out.stepK = stepK;  out.Pbridge = Pbridge;
out.T401at5 = Tbuck(3);  out.T4bare = T4bare;  out.T4 = T4;  out.VstopLow = VstopLow;  out.VlowMin = VlowMin;  out.noiseDiode = totalNoise(1);  out.noiseQcl = totalNoise(2);
out.micSum = eSum;  out.dVcell = dVcell;  out.Pq2Qcl = Pq2(2);  out.P36Qcl = P36(2);
file = fopen(fullfile(here, "results.json"), "w");
fprintf(file, "%s\n", jsonencode(out, PrettyPrint=true));
fclose(file);

%% 15. Functions
function T = boostLoop(f, val, vin, iout, aged, gm)
% Loop gain of U211. aged multiplies the ceramic capacitors, gm is the transconductance of the error amplifier.
s = 2i * pi * f;
vref = 1.229;  ri = 0.015;  vd = 0.45;                          % p. 5
ratio = val("R215") / (val("R214") + val("R215"));
vout = vref / ratio;  freq = 577e3 * 80e3 / val("R213");
d = 1 - vin / (vout + vd);
% Output network: first capacitors, then L212 with C220, C221 and the load. A regulator (U36) follows, so the load takes a
% constant current and has no resistance of its own.
z2 = 1 ./ (s * aged * val("C220") + 1 ./ (0.3 + 1 ./ (s * val("C221"))));
z1 = 1 ./ (s * aged * (val("C215") + val("C216") + val("C217")) + 1 ./ (s * val("L212") + 0.061 + z2));
zl = s * val("L211") + 0.028 + d * 0.075;                       % coil and switch, highest resistances
il = iout / (1 - d);  v = vout + vd;
gvd = z1 .* ((1-d) * v ./ zl - il) ./ (1 + z1 * (1-d)^2 ./ zl);
gid = (v - (1-d) * gvd) ./ zl;
se = 0.32 / val("R213") / (16 * (1-d) * 6e-12) + 0.5e-6 / 6e-12;   % V/s, equation 5
sn = vin / val("L211") * ri;
fm = freq / (sn + se);
zc = 1 ./ (1 ./ (val("R216") + 1 ./ (s * val("C218"))) + s * val("C219") + 1e-7);   % 10 Mohm inside, equation 30
T = ratio * gm * zc .* fm .* gvd ./ (1 + fm * ri * gid);
end

function T = buckLoop(f, val, vin, aged)
% Loop gain of U401, currents in amperes: 20 A/V from COMP to the peak current of the coil.
s = 2i * pi * f;
vout = 0.8 * (1 + val("R405") / val("R406"));  freq = 570e3;
zo = 1 ./ (s * aged * (val("C408") + val("C409")));       % the load takes a constant current: the worst case
zl = s * val("L402") + 0.0084 + 0.12;
gid = vin ./ (zl + zo);
gvd = gid .* zo;
fm = freq / ((vin - vout) / val("L402") + 4.5e6);
zc = 1 ./ (1 ./ (val("R403") + 1 ./ (s * val("C410"))) + s * val("C411"));
T = val("R406") / (val("R405") + val("R406")) * 92e-6 * zc .* 20 .* fm .* gvd ./ (1 + fm * gid);
end

function [fc, pm] = margins(f, T)
% Crossover frequency (last one) and phase margin in degrees.
k = find(abs(T) > 1, 1, "last");
fc = interp1(log(abs(T(k:k+1))), f(k:k+1), 0);
phase = 180/pi * unwrap(angle(T));
pm = 180 + interp1(f, phase, fc);
end

function H = currentResponse(f, g, cgd, cgs, t, val, rlaser)
% Laser current / wanted current: the formula of section 7. The response of the input filter is not included.
s = 2i * pi * f;
r = val("R23") ./ (1 + s * val("R23") * val("C40"));
b = val("R21") * (cgs ./ (g*r) + cgd * (1 + 1./(g*r) + rlaser./r));
H = val("R23") ./ r .* (1 + s*t) ./ (1 + s*t.*(1 + 1./(g*r)) + s.^2 * t .* b);
end

function d = distortion(mean, peak, f, ve, t, r23)
% Harmonics 2 to 7 of the current, relative to its fundamental. The equation is stiff where the current is small, so each step
% is solved implicitly, by Newton's method.
steps = 4096;  dt = 1 / f / steps;
k = t * ve / r23 / dt;
i = mean;  wave = zeros(1, steps);
for n = 1:3*steps                         % the first two periods only remove the start
    want = mean + peak * sin(2*pi*n/steps);
    old = i;
    for newton = 1:20
        error = i + k * log(i/old) - want;
        change = error / (1 + k/i);
        i = max(i - change, i/10);        % the current cannot become negative
        if abs(change) < 1e-12, break, end
    end
    if n > 2*steps, wave(n - 2*steps) = i; end
end
tones = abs(fft(wave));
d = norm(tones(3:8)) / tones(2);
end
