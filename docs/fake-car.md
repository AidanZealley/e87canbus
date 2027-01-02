# The fake car

`crates/core/src/fake_car.rs` is a pretend E90, for testing and learning without a car. Someone works
its controls, and it sends the messages that the units of a real one would.

It is as close as public information about related cars allows. **Nothing it does is known of our
car.** When the real car turns out to differ, change the fake one and its row below.

## Using it

The app's **Fake car** page shows it from the side, from above and from the driver's seat. Click a
part of a picture to work it, or use the controls beside them. Each says where its message is and how
sure that is when you point at it.

- **With no hub, or a simulated one,** it runs inside the app with simulated modules. The simulated
  button pad has nobody to press it, so only what you do on the page moves the car.
- **On a bench** it speaks for the car, and does what your modules ask. Allow the car's messages on
  K-CAN first. It goes on while you look at other pages, until you stop it or stop sending.
- **With a hub in the car** it has no page. To use it, press the hub's name at the top left and choose
  **Use the fake car**, which leaves that hub first.

It is right-hand drive. The drawings are our own, from published dimensions. They are line art to
recognise the car by, and not plans to measure from.

## Where it comes from

| Source | What it is | Used for |
|---|---|---|
| [veikkos/e90-can-cluster](https://github.com/veikkos/e90-can-cluster), MIT | Two minutes of K-CAN from a 2008 E90 M3, manual | Which ids there are, how often they come, their lengths and the meaning of most |
| [superwofy/E9X-M-CAN-Integration-Module](https://github.com/superwofy/E9X-M-CAN-Integration-Module), MIT | K-CAN from a 2011 E92 M3, and notes | Checking the above, and what the DTC, M and light messages mean |
| [BMW-E8x-E9x/opendbc](https://github.com/BMW-E8x-E9x/opendbc), MIT | Definitions for PT-CAN and F-CAN | Which ids are on those two buses |

None of the recordings are in this repository. The E90 one has part of a chassis number in id `380`,
so the fake car never sends that id. Ids that can hold a key's number, the mileage or the date have
invented contents, and so does every message that nobody understands.

## How sure it is

**Recorded** means it was seen in one of those recordings. **Documented** means somebody published it.
**Guessed** means it was made up to have something to show. `Control::source` says the same for each
control, and the app shows it.

| What | On K-CAN | How sure |
|---|---|---|
| Ignition | `130` | Recorded |
| Accelerator, engine speed, torque | `0AA`, `0A8` | Recorded |
| Brake and clutch | `0A8`, and brake pressure in `19E` | Recorded |
| Steering wheel | `0C4`, `0C8` | Recorded |
| Road speed, acceleration and turning | `1A0`, every 100 ms | Recorded |
| Wheel speeds, distance, speed shown to the driver | `0CE`, `1A6`, `1B4` | Recorded |
| Handbrake | `34F` | Recorded |
| Coolant and oil temperature | `1D0` | Recorded |
| Reverse, side and dipped lights | `21A` | Recorded |
| Main beam, fogs and brake lights | `21A` | Documented |
| Indicators and hazards | `1F6` | Documented |
| Wipers | `252` | Documented |
| Driver's door | `2FC`, `0EA` | Recorded |
| Other doors, boot and bonnet | `2FC` | Documented |
| Driver's window | `0FA`, `3B6` | Recorded, but how far it goes is a guess |
| Locking and unlocking | `23A`, `2FC` | Recorded |
| M button and seat heating | `1D6`, `1E8`, `22A` | Recorded |
| DTC button | `316` | Documented. Neither recorded car showed it being pressed |
| Stability control on, DTC, off or broken | `19E` | Documented |
| Fan speed | `242` | Guessed |
| Everything on PT-CAN and F-CAN | | Ids documented, timing guessed |
| How it accelerates, brakes and warms up | | Guessed |

It also does what other things on the bus ask:

| Request | What it does | How sure |
|---|---|---|
| `398` | Stability control on, DTC or off | Documented |
| `2B4` | Flashes the hazards, main beam or angel eyes | Documented |
| `6F1` to the lighting unit | Holds the front fogs on, for 5 s after the last request | Documented, but the 5 s is a guess |

## Hidden ids

The practice car is `Car::shuffled`, which is the same car with every id moved somewhere new, and
none of our modules. `Car::answers` works every control and compares what is sent, so its answers
cannot disagree with the car.
