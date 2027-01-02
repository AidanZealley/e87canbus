//! Writing firmware to a board over USB.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use cancraft_core::module::Version;
use cancraft_core::module::usb::BAUD;
use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::Flasher;
use espflash::image_format::Segment;
use espflash::target::{Chip, ProgressCallbacks};
use tokio::sync::mpsc;
use tokio_serial::SerialPortType;

use super::ModuleStatus;
use super::conversation::Event;

const FLASH_BAUD: u32 = 460_800;

/// The files PlatformIO builds for an ESP32 and where each goes in flash. Saved settings live
/// between them, at 0x9000, and are left alone.
const PARTS: [(&str, u32); 3] = [
    ("bootloader.bin", 0x1000),
    ("partitions.bin", 0x8000),
    (PROGRAM, 0x10000),
];
/// The only part that differs between modules, and so the one that says what it is.
const PROGRAM: &str = "firmware.bin";

/// Where built firmware is found: one folder per definition key.
#[derive(Debug, Clone)]
pub struct Firmware(PathBuf);

/// Firmware that is ready to install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub at: SystemTime,
    /// What a board will announce once it runs this.
    pub version: Version,
}

impl Firmware {
    pub fn in_project(root: &Path) -> Self {
        Self(root.join("firmware/.pio/build"))
    }

    /// What someone types in the project's folder to build it.
    pub fn build_command(module: &str) -> String {
        format!("pio run -d firmware -e {module}")
    }

    /// None until every part is there and the program says it is for this module.
    pub fn built(&self, module: &str) -> Option<Build> {
        let folder = self.0.join(module);
        if !PARTS.iter().all(|(file, _)| folder.join(file).is_file()) {
            return None;
        }
        let program = File::open(folder.join(PROGRAM)).ok()?;
        let at = program.metadata().and_then(|it| it.modified()).ok()?;
        let version = version(program, module).ok()?;
        Some(Build { at, version })
    }

    fn load(&self, module: &str) -> Result<Vec<Segment<'static>>, String> {
        let read = |(file, addr): (&str, u32)| {
            let path = self.0.join(module).join(file);
            let explain = |error: String| {
                let command = Self::build_command(module);
                format!("{}: {error}. Build it first: {command}", path.display())
            };
            let mut data = fs::read(&path).map_err(|error| explain(error.to_string()))?;
            if file == PROGRAM {
                version(data.as_slice(), module).map_err(explain)?;
            }
            // Flash is written in whole words.
            data.resize(data.len().next_multiple_of(4), 0xFF);
            let data = Cow::Owned(data);
            Ok(Segment { addr, data })
        };
        PARTS.into_iter().map(read).collect()
    }
}

/// The version of a built program, if it is for this module.
///
/// ESP-IDF puts a description of the program at the same place in every one. Ours is filled in by
/// `describe` in `firmware/lib/module/src/esp_board.h`, from the version the module announces.
fn version(mut program: impl Read, module: &str) -> Result<Version, String> {
    // The file's header and the first segment's, then `esp_app_desc_t` as far as the name.
    let mut start = [0; 32 + 80];
    program
        .read_exact(&mut start)
        .map_err(|error| error.to_string())?;
    let description = &start[32..];
    if description[..4] != 0xABCD_5432_u32.to_le_bytes() {
        return Err("it does not say what it is".into());
    }
    let text = |field: &[u8]| {
        let text = field.split(|byte| *byte == 0).next().unwrap_or_default();
        String::from_utf8_lossy(text).into_owned()
    };
    let (version, name) = (text(&description[16..48]), text(&description[48..80]));
    if name != module {
        return Err(format!("it is {name:?}, not {module:?}"));
    }
    let parts = version.split('.').map(|part| part.parse().ok());
    match parts.collect::<Option<Vec<u8>>>().as_deref() {
        Some(&[major, minor, patch]) => Ok(Version(major, minor, patch)),
        _ => Err(format!("its version is {version:?}")),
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

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    /// The start of a real build, without what does not matter here.
    fn program(version: &str, name: &str) -> Vec<u8> {
        let mut file = vec![0; 32 + 256];
        file[0] = 0xE9;
        file[32..36].copy_from_slice(&[0x32, 0x54, 0xCD, 0xAB]);
        file[48..48 + version.len()].copy_from_slice(version.as_bytes());
        file[80..80 + name.len()].copy_from_slice(name.as_bytes());
        file
    }

    #[test]
    fn a_build_is_known_by_what_the_program_says() {
        let project = TempDir::new().unwrap();
        let firmware = Firmware::in_project(project.path());
        let folder = project.path().join("firmware/.pio/build/steering");
        fs::create_dir_all(&folder).unwrap();
        for (file, _) in PARTS {
            assert_eq!(firmware.built("steering"), None);
            assert!(firmware.load("steering").is_err());
            fs::write(folder.join(file), program("0.3.12", "steering")).unwrap();
        }
        let built = firmware.built("steering").unwrap();
        assert_eq!(built.version, Version(0, 3, 12));
        assert_eq!(firmware.load("steering").unwrap().len(), 3);
        assert_eq!(firmware.built("button-pad"), None);

        let of_arduino = program("1088015", "arduino-lib-builder");
        for wrong in [
            program("0.3.12", "button-pad"),
            program("0.3", "steering"),
            program("0.3.256", "steering"),
            of_arduino,
            vec![0; 400],
            vec![],
        ] {
            fs::write(folder.join(PROGRAM), wrong).unwrap();
            assert_eq!(firmware.built("steering"), None);
            assert!(firmware.load("steering").is_err());
        }
    }
}
