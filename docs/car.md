# The car

A 2005 BMW E87 130i with the N52 engine, used only on track. The interior is partly stripped. The
iDrive screen and controller are gone, leaving a free K-CAN connector. The DTC button, instrument
cluster and bi-xenon lights are fitted. The front fogs are removed but their plugs remain.

Nothing on this page has been measured on this car unless it says so.

## CAN buses

| Bus | Speed | Carries |
|---|---|---|
| K-CAN | 100 kbit/s | Body: lights, cluster, car access, climate. Our modules |
| PT-CAN | 500 kbit/s | Powertrain: engine, DSC, junction box |
| F-CAN | 500 kbit/s | Chassis: steering angle, yaw sensor, DSC |

The OBD port sits behind a gateway that filters traffic, so it cannot replace a direct connection.

| Bus | Where to connect |
|---|---|
| K-CAN | The free iDrive connector behind the dash |
| PT-CAN | The junction box |
| F-CAN | BMW's training documents show it looped through the junction box. Otherwise, the DSC unit |

Use a matching connector or a proper splice, not Scotchloks. Check every pin against the wiring
diagram and with a multimeter first.

## How BMW wired the features we want

**DSC off.** The DTC button is wired to the junction box, which reports it on CAN as `0x316`. The DSC
unit times the long press. An E92 project turns DSC off directly with `0x398`. See `car/actions.toml`.

**Main-beam flash.** The stalk is wired straight to the lighting unit, so copying the stalk's CAN
message probably does nothing. Options to try, in order:

1. LED spots on the original fog plugs, switched with the lighting unit's diagnostic messages.
2. A small lights module driving the LED spots directly.
3. The alarm's light request, `0x2B4`, which flashes the xenons at a speed the car chooses.

## Sources

- [E9X M CAN Integration Module](https://github.com/superwofy/E9X-M-CAN-Integration-Module), MIT licensed
- [BMW E90 Dynamic Driving Systems](https://archive.org/download/BMWTechnicalTrainingDocuments/ST502%20E90%20Complete%20Vehicle/05_E90%20Dynamic%20Driving%20Systems.pdf)
- [Steering column switch manual](https://workshop-manuals.com/bmw/3_series_e90/m3_s65_sal/6_si_techniques/61__general_electrical_system/6_sbt__steering_column_switch_e70_e71_e81_e82_e87_e90_e91_e92_e93/page_3682/)
