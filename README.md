# CANcraft

Tools and modules for a track-only 2005 BMW E87 130i.

- **Modules** are small ESP32 boards fitted near where they are needed. Each does its whole job
  using only 12 V and K-CAN. The button pad is first and steering assistance is next.
- **The hub** is a Raspberry Pi wired to all three of the car's CAN buses. One USB-C cable powers it
  and connects it to a laptop. It is off the rest of the time, and no module depends on it.
- **The app** shows the car, records and explores CAN traffic, and sets up modules. On a bench it can
  pretend to be the car, or play the modules a recording. An agent in a terminal can join the same
  investigation with the `cancraft` command.

Start with [the architecture](docs/architecture.md). To set up a board, see
[bringing up a module](docs/modules.md).

## Try it without a car

Install [Rust](https://rustup.rs). On a Mac, also install Xcode. Then start the app and choose **Use
the fake car**, a pretend E90 to drive and look at:

```sh
cargo run -p cancraft-app
```

**Practise finding messages** is the same car with its controls hidden in ids that you have to find.

For a simulated car that drives itself, run a pretend hub in one terminal and point the app at it in
another:

```sh
cargo run -p cancraft-hub -- --simulate
cargo run -p cancraft-app -- --hub 127.0.0.1
```

With the app open, `cargo run -p cancraft-cli -- trace` lists the same traffic in a terminal. To
work without a screen, leave `cargo run -p cancraft-cli -- serve --hub 127.0.0.1` running instead of
the app.

`--simulate --bench` leaves out the car, so [the fake one](docs/fake-car.md) can speak for it, as with
modules on a real bench.

[Finding messages together](docs/sniffing.md) explains how a person and an agent run an
investigation.

[Setting up a hub](docs/hub-setup.md) turns a Raspberry Pi into the real one, and
[the bench](docs/bench.md) joins it to a button pad on a desk.

To make an ordinary Mac app, run `scripts/package-mac.sh`. It makes `target/CANcraft.app`, and
`--install` also copies it to Applications. The first time, the app may ask for this folder, and
macOS asks to allow access to devices on your local network, which is how it sees the hub.

## Layout

| Folder | Contents |
|---|---|
| `car/` | What is known about the car: messages, control units and what buttons can do. Also the profiles made for a button pad |
| `modules/` | One definition file per module type |
| `crates/core` | Shared data types and both wire protocols |
| `crates/engine` | The live state behind the app and the `cancraft` command |
| `crates/hub`, `crates/cli`, `crates/app` | The three programs |
| `firmware/` | ESP32 module firmware |
| `docs/` | Documentation, also shown inside the app |

The earlier Python version is kept at the tag `archive/python-coordinator`.
