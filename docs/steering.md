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

## What the firmware does so far

`firmware/steering` holds everything except the driver, which has not been chosen. The bench build
works out the current it would ask for, reports it, and sets up no output at all.

- No assistance when road speed is missing for 200 ms, is unreadable, or changes faster than a car can.
  Speed is trusted again after five messages in a row make sense.
- After an impossible drop, a steady low speed is never believed, however long it lasts. Otherwise a
  failed speed message of 0 would give full assistance at speed. Coming back to a possible speed, a
  silence or a restart clears it.
- Assistance leaves at once and arrives gradually, reaching full in about 1.6 seconds.
- A disconnected, shorted or misbehaving valve stays switched off until the module restarts.

On a desk, the app's [fake car](fake-car.md) can give it a road speed. Its Jump buttons change that
faster than a car can, to check that it is not believed. See [bringing up a module](modules.md).

Every limit is in `road_speed.h`, `valve.h` or `steering.h`, and none has been checked on the car.

## Measure before building the driver

With the car off and the valve unplugged:

1. The resistance across the valve's two pins, cold and then warm. "OL" means it is broken.
2. The resistance from each pin to the car's ground. It should be open.

On the bench, with a current-limited supply:

3. The current at a few voltages, up to 860 mA. That shows whether 12 V is always enough.
4. How long the current takes to rise and fall, with an oscilloscope. It decides the switching
   frequency and the controller's two gains.
5. Whether the valve makes an audible noise at the switching frequency.

In the car, recording K-CAN at `listen`:

6. How often `0x1A0` is sent. The firmware gives up after 200 ms, so it must be well under that.
7. That `0x1A0` agrees with a GPS speed, and is 0 when stopped.
8. What the rest of `0x1A0` holds. A counter in it would let the firmware notice a speed that is
   frozen, which it cannot do now.
9. What `0x1A0` does when a wheel locks or spins, as that may look like an impossible change.

## Choosing the driver

Choose one rated for the measured current, with current measurement and a diode for the coil. Two
things software cannot do for it:

- **Stay off by itself.** The output must be off while the ESP32 starts, restarts or is unpowered, so
  it needs a pull-down resistor and a pin that is quiet at start-up.
- **Survive failing on.** If the driver sticks on, the firmware reports it but cannot stop it. A fuse
  or a second switch must.

Heavy steering during quick corrections can also come from the pump not keeping up, which the valve
cannot fix.
