# Steering assistance

The car has an E9x M3 steering rack. Its Servotronic valve makes the steering lighter as current
increases. With no current, the steering is at its heaviest. BMW designed it to fail that way, and
this car has been driven like that.

A switched 6 V supply once made parking lighter. It no longer works, and the cause is unknown. Driving
with it on felt fine, but less assistance was preferred at speed. Heavy steering when catching a slide
at lower speeds is the main complaint.

## Reference curves

From an E92 M3 Servotronic unit's settings, as published by the
[E9X M CAN Integration Module](https://github.com/superwofy/E9X-M-CAN-Integration-Module) and decoded
to valve current. The decoding is ours and has not been checked against a real unit.

| km/h | 0 | 5 | 15 | 30 | 45 | 60 | 80 | 100 | 120 | 200 |
|---|---|---|---|---|---|---|---|---|---|---|
| Normal, mA | 799 | 785 | 583 | 477 | 443 | 423 | 386 | 317 | 68 | 0 |
| Sport, mA | 799 | 785 | 527 | 433 | 386 | 362 | 283 | 163 | 3 | 0 |

BMW's unit measures the actual current, adjusts to hold it, and detects a disconnected or shorted
valve. Ours must too.

## Before building the driver

1. Unplug the valve and measure the resistance across its two pins. "OL" means it is broken.
2. On the bench, apply a current-limited supply and note the current at a few voltages.
3. Choose a driver rated for that current, with current measurement and a diode for the coil.

Heavy steering during quick corrections can also come from the pump not keeping up, which the valve
cannot fix.
