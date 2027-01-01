//! Writing firmware to a board over USB.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use e87_core::module::usb::BAUD;
use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::Flasher;
use espflash::image_format::Segment;
use espflash::target::{Chip, ProgressCallbacks};
use tokio::sync::mpsc;
use tokio_serial::SerialPortType;

use super::ModuleStatus;
use super::session::Event;

const FLASH_BAUD: u32 = 460_800;

/// The files PlatformIO builds for an ESP32 and where each goes in flash. Saved settings live
/// between them, at 0x9000, and are left alone.
const PARTS: [(&str, u32); 3] = [
    ("bootloader.bin", 0x1000),
    ("partitions.bin", 0x8000),
    ("firmware.bin", 0x10000),
];

/// Where built firmware is found: one folder per definition key.
#[derive(Debug, Clone)]
pub struct Firmware(PathBuf);

impl Firmware {
    pub fn in_project(root: &Path) -> Self {
        Self(root.join("firmware/.pio/build"))
    }

    fn load(&self, module: &str) -> Result<Vec<Segment<'static>>, String> {
        let read = |(file, addr): (&str, u32)| {
            let path = self.0.join(module).join(file);
            let mut data = fs::read(&path).map_err(|error| {
                format!(
                    "{}: {error}. Build it first: pio run -d firmware -e {module}",
                    path.display()
                )
            })?;
            // Flash is written in whole words.
            data.resize(data.len().next_multiple_of(4), 0xFF);
            let data = Cow::Owned(data);
            Ok(Segment { addr, data })
        };
        PARTS.into_iter().map(read).collect()
    }
}

/// Returns once the board has been written, checked and restarted.
pub async fn run(
    port: &str,
    module: &str,
    firmware: &Firmware,
    events: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let parts = firmware.load(module)?;
    let (port, module, events) = (port.to_owned(), module.to_owned(), events.clone());
    // The library blocks. If the board is unplugged it fails by itself within seconds.
    tokio::task::spawn_blocking(move || write(&port, &module, &parts, &events))
        .await
        .map_err(|error| error.to_string())?
}

fn write(
    port: &str,
    module: &str,
    parts: &[Segment<'_>],
    events: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let mut progress = Progress {
        module,
        events,
        sizes: parts.iter().map(|part| part.data.len()).collect(),
        written: 0,
        part: 0,
        chunks: 1,
    };
    progress.report(0.0);
    let usb = tokio_serial::available_ports()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find_map(|it| match it.port_type {
            SerialPortType::UsbPort(usb) if it.port_name == port => Some(usb),
            _ => None,
        })
        .ok_or("the board was unplugged")?;
    let serial = tokio_serial::new(port, BAUD)
        .timeout(Duration::from_secs(3))
        .open_native()
        .map_err(|error| error.to_string())?;
    let connection = Connection::new(
        serial,
        usb,
        ResetAfterOperation::HardReset,
        ResetBeforeOperation::DefaultReset,
        BAUD,
    );
    let explain = |error: espflash::Error| {
        format!(
            "{error}. Remove any microSD card, then hold the board's boot button while trying again"
        )
    };
    let chip = Some(Chip::Esp32);
    let mut flasher =
        Flasher::connect(connection, true, true, true, chip, Some(FLASH_BAUD)).map_err(explain)?;
    flasher
        .write_bins_to_flash(parts, &mut progress)
        .map_err(explain)?;
    flasher
        .connection()
        .reset_after(true, Chip::Esp32)
        .map_err(|error| error.to_string())
}

struct Progress<'a> {
    module: &'a str,
    events: &'a mpsc::Sender<Event>,
    sizes: Vec<usize>,
    written: usize,
    part: usize,
    chunks: usize,
}

impl Progress<'_> {
    fn report(&self, of_this_part: f32) {
        let total: usize = self.sizes.iter().sum();
        let current = self.sizes.get(self.part).copied().unwrap_or(0) as f32;
        let status = ModuleStatus::Installing {
            module: self.module.into(),
            progress: (self.written as f32 + current * of_this_part) / total as f32,
        };
        let _ = self.events.blocking_send(Event::Status(status));
    }
}

impl ProgressCallbacks for Progress<'_> {
    fn init(&mut self, _: u32, chunks: usize) {
        self.chunks = chunks;
    }

    fn update(&mut self, chunk: usize) {
        self.report(chunk as f32 / self.chunks as f32);
    }

    fn verifying(&mut self) {}

    /// Also called for a part that is already on the board, without `init`.
    fn finish(&mut self, _skipped: bool) {
        self.written += self.sizes[self.part];
        self.part += 1;
        self.report(0.0);
    }
}
