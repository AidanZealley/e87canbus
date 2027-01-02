# Working in this repository

Read [docs/architecture.md](docs/architecture.md) first. It says who owns each piece of state and
lists rules that protect the car. A change that breaks one of those rules is wrong even if it works.

## Commands

```sh
cargo test                                     # everything except the app; seconds
cargo clippy --all-targets -- -D warnings
cargo fmt --all
cargo test -p cancraft-app                     # the first app build takes several minutes
scripts/screenshot-app.sh out.png              # see the app without a screen
cargo run -p cancraft-hub -- --simulate        # traffic without a car; open the app with --hub 127.0.0.1
cargo run -p cancraft-hub -- --simulate --bench  # our modules without a car's traffic
scripts/test-can.sh                            # the hub's CAN code, on Linux's virtual buses; needs sudo
cargo run -p cancraft-cli -- help              # join the investigation open in the app
pio test -d firmware -e native                 # firmware logic, without a board
pio run -d firmware                            # every module's firmware
UPDATE_HEADERS=1 cargo test -p cancraft-core --test firmware_headers   # after editing modules/*.toml
```

## Conventions

- `crates/core` is pure data and functions. No sockets, files, clocks or threads.
- Only the engine writes `car/` and `investigations/`, and only its one task changes state.
- Represent each situation as one enum, not several flags that must agree.
- Wire formats have a fixed-bytes test in Rust. Firmware tests use the same bytes.
- Check whether a dependency already does something before writing it, and read its real source or
  docs before calling it.
- Comments explain why. Names and types explain what.

## Facts about the car

Nothing is true of this car until it has been recorded on this car. New entries in
`car/messages.toml` start as `reported`, with a link to where they came from.

This repository is public. Recordings can contain the VIN, so `investigations/` is ignored. Never
commit a recording, VIN, key or personal detail.
