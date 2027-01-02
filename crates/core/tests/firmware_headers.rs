//! Keeps the firmware's headers in step with the definition files and this crate, so that no id,
//! limit or default is typed twice. After changing any of them, run:
//!
//! ```sh
//! UPDATE_HEADERS=1 cargo test -p cancraft-core --test firmware_headers
//! ```

use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use cancraft_core::can::Bus;
use cancraft_core::catalogue::Messages;
use cancraft_core::module::uds::{self, Refusal, Routine};
use cancraft_core::module::{Definition, Encoding, Kind, Node, Value, curve, isotp, usb};
use cancraft_core::{action, module};

const NOTICE: &str = "// Generated. See crates/core/tests/firmware_headers.rs.\n#pragma once\n\n";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn definitions() -> Vec<Definition> {
    let files = fs::read_dir(repository().join("modules")).unwrap();
    files
        .map(|file| Definition::parse(&fs::read_to_string(file.unwrap().path()).unwrap()).unwrap())
        .collect()
}

#[test]
fn the_firmware_headers_are_up_to_date() {
    let mut headers = vec![("protocol".to_owned(), protocol())];
    for definition in definitions() {
        headers.push((definition.key.clone(), header(&definition)));
    }
    for (name, wanted) in headers {
        let path = repository().join(format!("firmware/generated/{name}.h"));
        if std::env::var_os("UPDATE_HEADERS").is_some() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &wanted).unwrap();
        }
        let found = fs::read_to_string(&path).unwrap_or_default();
        assert!(
            found == wanted,
            "{} is out of date. Run: UPDATE_HEADERS=1 cargo test -p cancraft-core --test firmware_headers",
            path.display()
        );
    }
}

/// What every module shares.
fn protocol() -> String {
    let speed =
        Messages::parse(&fs::read_to_string(repository().join("car/messages.toml")).unwrap())
            .unwrap()
            .messages
            .into_iter()
            .find(|it| it.bus == Bus::Kcan && it.name == "Road speed")
            .expect("the steering module needs the road speed message");
    let signal = &speed.signals[0];
    assert_eq!((signal.start, signal.length, signal.scale), (0, 12, 0.1));

    let base = |id: cancraft_core::can::CanId| hex(id.raw() - 1);
    let first = Node::new(1);
    let constants = [
        ("uint8_t version", module::PROTOCOL.to_string()),
        ("uint16_t announce_base", base(first.announce_id())),
        ("uint16_t request_base", base(first.request_id())),
        ("uint16_t response_base", base(first.response_id())),
        ("uint16_t command_base", base(first.command_id())),
        ("uint16_t identity_id", hex(uds::IDENTITY)),
        ("uint16_t module_key_id", hex(uds::MODULE_KEY)),
        ("uint16_t serial_number_id", hex(uds::SERIAL_NUMBER)),
        ("uint16_t node_id", hex(uds::NODE)),
        ("uint16_t access_id", hex(uds::ACCESS)),
        ("uint16_t saved", hex(uds::SAVED)),
        ("uint16_t first_defined_id", hex(uds::DEFINED.start)),
        ("uint16_t last_defined_id", hex(uds::DEFINED.end - 1)),
        ("uint8_t revisions", module::REVISIONS.to_string()),
        ("uint16_t save", hex(Routine::Save as u16)),
        ("uint16_t revert", hex(Routine::Revert as u16)),
        ("uint16_t defaults", hex(Routine::Defaults as u16)),
        ("uint8_t unsupported", hex(Refusal::Unsupported as u16)),
        ("uint8_t wrong_length", hex(Refusal::Length as u16)),
        ("uint8_t wrong_conditions", hex(Refusal::Conditions as u16)),
        ("uint8_t out_of_range", hex(Refusal::Range as u16)),
        ("uint8_t storage_failed", hex(Refusal::Storage as u16)),
        ("size_t max_message", uds::MAX_MESSAGE.to_string()),
        ("uint32_t block_size", isotp::BLOCK_SIZE.to_string()),
        ("uint32_t usb_baud", usb::BAUD.to_string()),
        ("uint8_t button_format", action::FORMAT.to_string()),
        ("size_t button_header", action::HEADER_LEN.to_string()),
        ("size_t button_step", action::STEP_LEN.to_string()),
        ("size_t max_steps", action::MAX_STEPS.to_string()),
        ("uint32_t rule_fresh_ms", action::RULE_FRESH_MS.to_string()),
        (
            "uint32_t shortest_round_ms",
            action::SHORTEST_ROUND_MS.to_string(),
        ),
        ("size_t curve_points", curve::POINTS.to_string()),
        ("uint16_t max_milliamps", curve::MAX_MILLIAMPS.to_string()),
        (
            "uint16_t max_decikph",
            (curve::MAX_KPH as u16 * 10).to_string(),
        ),
        ("uint16_t road_speed_id", hex(speed.id.raw())),
    ];
    let mut text =
        format!("{NOTICE}#include <cstddef>\n#include <cstdint>\n\nnamespace protocol {{\n");
    for (name, value) in constants {
        writeln!(text, "inline constexpr {name} = {value};").unwrap();
    }
    text.push_str("}  // namespace protocol\n");
    text
}

/// One module's definition file as a table.
fn header(definition: &Definition) -> String {
    let namespace = identifier(&definition.key);
    let mut text = format!("{NOTICE}#include <definition.h>\n\nnamespace {namespace} {{\n");
    for setting in &definition.settings {
        constant(&mut text, "setting", &setting.key, &hex(setting.id));
    }
    for reading in &definition.readings {
        constant(&mut text, "reading", &reading.key, &hex(reading.id));
    }
    for fault in &definition.faults {
        constant(&mut text, "fault", &fault.key, &hex(1 << fault.bit));
    }

    let mut rows = String::new();
    for setting in &definition.settings {
        let name = identifier(&setting.key);
        let default = setting.kind.encode(&setting.kind.default_value()).unwrap();
        writeln!(
            text,
            "inline constexpr uint8_t default_{name}[] = {{{}}};",
            bytes(&default)
        )
        .unwrap();
        let (kind, length, limits) = match &setting.kind {
            Kind::Toggle { .. } => ("Toggle", 1, String::new()),
            Kind::Number {
                encoding, min, max, ..
            } => {
                let raw = |limit: f64| raw(&setting.kind, *encoding, limit);
                let length = match encoding {
                    Encoding::U8 => 1,
                    Encoding::U16 | Encoding::I16 => 2,
                    Encoding::U32 => 4,
                };
                let kind = if *encoding == Encoding::I16 {
                    "Signed"
                } else {
                    "Unsigned"
                };
                let limits = format!(", .min = {}, .max = {}", raw(*min), raw(*max));
                (kind, length, limits)
            }
            Kind::Choice { options, .. } => {
                let options: Vec<u8> = options.iter().map(|option| option.value).collect();
                writeln!(
                    text,
                    "inline constexpr uint8_t options_{name}[] = {{{}}};",
                    bytes(&options)
                )
                .unwrap();
                ("Choice", 1, format!(", .options = options_{name}"))
            }
            Kind::Button => ("Button", 0, String::new()),
            Kind::SteeringCurve { .. } => ("SteeringCurve", curve::ENCODED_LEN, String::new()),
        };
        writeln!(
            rows,
            "    {{.id = {}, .count = {}, .kind = Kind::{kind}, .length = {length}, \
             .fallback = default_{name}{limits}}},",
            hex(setting.id),
            setting.count,
        )
        .unwrap();
    }
    let fault = |key| {
        let fault = definition.faults.iter().find(|it| it.key == key).unwrap();
        hex(1 << fault.bit)
    };
    write!(
        text,
        "inline constexpr Setting settings[] = {{\n{rows}}};\n\
         inline constexpr Definition definition = {{\n    \
         .key = \"{}\",\n    .type = {},\n    .node = {},\n    .can_fault = {},\n    \
         .settings_fault = {},\n    .settings = settings,\n}};\n\
         static_assert(fits(definition));\n}}  // namespace {namespace}\n",
        definition.key,
        definition.module_type,
        definition.node.number(),
        fault("can"),
        fault("settings"),
    )
    .unwrap();
    text
}

/// A limit as the number that travels.
fn raw(kind: &Kind, encoding: Encoding, limit: f64) -> i64 {
    let bytes = kind.encode(&Value::Number(limit)).unwrap();
    let value = bytes
        .iter()
        .fold(0_i64, |all, byte| all << 8 | i64::from(*byte));
    if encoding == Encoding::I16 {
        i64::from(value as i16)
    } else {
        value
    }
}

fn constant(text: &mut String, kind: &str, key: &str, value: &str) {
    let key = identifier(key);
    writeln!(text, "inline constexpr uint16_t {kind}_{key} = {value};").unwrap();
}

fn identifier(key: &str) -> String {
    key.replace('-', "_")
}

fn hex(value: u16) -> String {
    format!("{value:#06x}")
}

fn bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
