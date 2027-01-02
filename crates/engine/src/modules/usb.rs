//! Finding boards plugged in by USB, and opening their ports.

use std::collections::BTreeSet;
use std::time::Duration;

use cancraft_core::module::usb::BAUD;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_serial::{SerialPort, SerialPortBuilderExt, SerialPortInfo, SerialPortType};

use super::line::UsbLine;

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// WCH, who make the WeAct board's USB chip. Every board with one looks the same from here, so
/// this only decides which ports are worth asking.
const WCH: u16 = 0x1A86;

/// Reports which ports are there whenever that changes, until dropped.
pub struct Ports {
    pub changes: mpsc::Receiver<BTreeSet<String>>,
    task: JoinHandle<()>,
}

impl Drop for Ports {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Ports {
    pub fn watch() -> Self {
        let (report, changes) = mpsc::channel(4);
        let task = tokio::spawn(async move {
            let mut before = BTreeSet::new();
            loop {
                // Listing ports asks the operating system and can block.
                let Ok(now) = tokio::task::spawn_blocking(board_ports).await else {
                    return;
                };
                if now != before {
                    if report.send(now.clone()).await.is_err() {
                        return;
                    }
                    before = now;
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        });
        Self { changes, task }
    }
}

fn board_ports() -> BTreeSet<String> {
    let ports = tokio_serial::available_ports().unwrap_or_default();
    ports
        .into_iter()
        .filter(is_board)
        .map(|port| port.port_name)
        .collect()
}

fn is_board(port: &SerialPortInfo) -> bool {
    // macOS lists each device twice. Opening the `tty` one waits for a modem to answer.
    !port.port_name.starts_with("/dev/tty.")
        && matches!(&port.port_type, SerialPortType::UsbPort(usb) if usb.vid == WCH)
}

pub fn open(name: &str) -> Result<UsbLine, String> {
    let mut port = tokio_serial::new(name, BAUD)
        .open_native_async()
        .map_err(|error| error.to_string())?;
    // These two lines drive the board's reset and boot pins. Releasing them in this order never
    // passes through the combination that holds the board in reset.
    let released = port
        .write_request_to_send(false)
        .and_then(|()| port.write_data_terminal_ready(false));
    released.map_err(|error| error.to_string())?;
    Ok(UsbLine::new(port))
}
