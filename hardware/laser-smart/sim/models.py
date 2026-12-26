"""Models of the active parts, built from their data sheets.

They are not the models of the manufacturers.  Each one only holds what matters here, and `calibration` compares the
power transistors with their data sheet: a simulation is worth what its models are worth.
"""

# LTC2050HV: gain-bandwidth 3 MHz, slew rate 2 V/us, output from rail to rail.  Its second pole and its output resistance
# are not in the data sheet: 6 MHz and 200 ohm are assumptions, which laser.py varies.  The rails are
# resistors that act above them only: ngspice does not converge well on ideal diodes.
OPAMP = """
.subckt opamp p n vdd out rout=200 pole=6e6
Bgm 0 x i=2e-3*tanh((v(p)-v(n))*18.85e-3/2e-3)
Cx x 0 1n
Rx x 0 100meg
Bclamp x 0 i=v(x) > v(vdd) ? (v(x)-v(vdd))*0.1 : (v(x) < 0 ? v(x)*0.1 : 0)
Epole y0 0 x 0 1
Rpole y0 y 1k
Cpole y 0 {1/(6.2832*1k*pole)}
Eout z 0 y 0 1
Rout z out {rout}
.ends
"""

# gate, drain, source.  At 0.1 A this 300 A transistor works under its threshold, where its current is multiplied by ten every
# 0.18 V (figure 3 of its data sheet).  vto, kp, ksubthres and rs are adjusted together on this curve from 0.1 A to 250 A, and
# `calibration` of laser.py checks it: a model with a steeper start makes the distortion of the modulation look too good.
# Rg and the capacitances are inside the model of ngspice.
IRLB3034 = (".model irlb3034 vdmos(nchan vto=2.415 kp=2500 ksubthres=0.15 rd=0.4m rs=0.5m rg=2 cgs=9.4n cgdmax={reverse}"
            " cgdmin=0.9n a=0.5 cjo=2.5n is=1e-11)")
BS170 = ".model bs170 vdmos(nchan vto={vto} kp=0.15 rd=1 rs=0.5 rg=10 cgs=25p cgdmax=20p cgdmin=5p cjo=20p is=1e-13)"
AOD4184A = (".model aod4184a vdmos(nchan vto=2.2 kp=137 rd=2.2m rs=1.5m rg=3.5 cgs=1.6n cgdmax=1.1n cgdmin=0.13n a=0.6"
            " cjo=0.5n is=1e-11 tt=20n)")
AOD4185 = (".model aod4185 vdmos(pchan vto=-2.0 kp=90 rd=5m rs=4.5m rg=4 cgs=2.8n cgdmax=1.9n cgdmin=0.17n a=0.6"
           " cjo=0.6n is=1e-11 tt=30n)")
