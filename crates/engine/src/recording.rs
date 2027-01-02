//! An investigation's folder: `investigation.toml` for what was said and `frames.log` for
//! what was seen.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write as _};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use cancraft_core::action::Sequence;
use cancraft_core::can::{CanId, TimedFrame};
use cancraft_core::candump;
use serde::Deserialize;

use crate::clock::now_us;
use crate::history::History;
use crate::investigation::{Investigation, InvestigationInfo};
use crate::press;
use crate::project::{ProjectError, load, replace};

const ABOUT: &str = "investigation.toml";
const FRAMES: &str = "frames.log";

/// The open investigation. Ends it when dropped, so closing the app is a clean ending too.
pub struct Recording {
    folder: PathBuf,
    investigation: Investigation,
    /// `None` once it has ended. It can still be added to, but what was recorded never changes.
    log: Option<Log>,
}

struct Log {
    file: File,
    /// How much of `frames.log` is whole lines.
    whole: u64,
    /// Whether frames were missing from the hub's latest status.
    losing: bool,
}

impl Recording {
    /// Fails if the investigation's folder already exists.
    pub fn start(investigations: &Path, info: InvestigationInfo) -> io::Result<Self> {
        let folder = investigations.join(&info.name);
        fs::create_dir(&folder)?;
        let recording = Self {
            log: Some(Log {
                file: File::options()
                    .append(true)
                    .create_new(true)
                    .open(folder.join(FRAMES))?,
                whole: 0,
                losing: false,
            }),
            folder,
            investigation: Investigation {
                info,
                frames: 0,
                lost: 0,
                problem: None,
                approved: Vec::new(),
                entries: Vec::new(),
            },
        };
        recording.save(&recording.investigation)?;
        Ok(recording)
    }

    /// Opens one that has ended, to add to what was said. Nothing approved then is approved now.
    pub fn reopen(root: &Path, name: &str) -> Result<Self, ProjectError> {
        let SavedInvestigation {
            mut investigation,
            folder,
        } = SavedInvestigation::read(root, name)?;
        let fail = |error: io::Error| ProjectError::new(&folder, error);
        investigation.approve(Vec::new());
        if investigation.info.ended_us.is_none() {
            // It was cut short, and its last frame is the last that is known of it.
            let written = fs::metadata(folder.join(FRAMES)).and_then(|it| it.modified());
            let since = written.map_err(fail)?.duration_since(UNIX_EPOCH);
            let written_us = since.unwrap_or_default().as_micros() as u64;
            // File times are rounded down, so what was said last may seem to come after it.
            let said = investigation.entries.iter().map(|entry| entry.at_us);
            let said_us = said.max().unwrap_or(investigation.info.started_us);
            investigation.end(written_us.max(said_us));
        }
        let recording = Self {
            log: None,
            folder: folder.clone(),
            investigation,
        };
        recording.save(&recording.investigation).map_err(fail)?;
        Ok(recording)
    }

    pub fn investigation(&self) -> &Investigation {
        &self.investigation
    }

    /// Saves before changing anything, so what is shown is always what is on disk.
    pub fn edit<T>(
        &mut self,
        edit: impl FnOnce(&mut Investigation) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut investigation = self.investigation.clone();
        let result = edit(&mut investigation)?;
        self.save(&investigation)
            .map_err(|error| error.to_string())?;
        self.investigation = investigation;
        Ok(result)
    }

    /// Writes straight to the file with no buffer of our own, so a crash loses nothing.
    pub fn record(&mut self, frames: &[TimedFrame]) {
        let Some(log) = &mut self.log else { return };
        let mut lines = String::with_capacity(frames.len() * 48);
        for frame in frames {
            candump::write_line(frame, &mut lines);
        }
        match log.file.write_all(lines.as_bytes()) {
            Ok(()) => {
                log.whole += lines.len() as u64;
                self.investigation.frames += frames.len() as u64;
                self.investigation.problem = None;
            }
            Err(error) => {
                // Part of a line may have been written. The next batch must start on a new one.
                let _ = log.file.set_len(log.whole);
                self.investigation.lost += frames.len() as u64;
                self.investigation.problem = Some(format!("frames are not being saved: {error}"));
            }
        }
    }

    /// Adds up frames that never reached this computer. Call it for every hub status, with zero
    /// when all is well. Returns whether a new bad spell has just begun.
    pub fn lost(&mut self, frames: u64) -> bool {
        let Some(log) = &mut self.log else {
            return false;
        };
        let was_losing = std::mem::replace(&mut log.losing, frames > 0);
        self.investigation.lost += frames;
        log.losing && !was_losing
    }

    fn save(&self, investigation: &Investigation) -> io::Result<()> {
        let text = toml::to_string_pretty(investigation).map_err(io::Error::other)?;
        replace(&self.folder.join(ABOUT), &text)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let ended = match self.investigation.is_recording() {
            false => Ok(()),
            true => self.edit(|investigation| {
                investigation.end(now_us());
                Ok(())
            }),
        };
        let synced = self.log.as_ref().map_or(Ok(()), |log| log.file.sync_data());
        if let Err(error) = ended.and(synced.map_err(|it| it.to_string())) {
            eprintln!("could not finish {}: {error}", self.folder.display());
        }
    }
}

/// Every investigation in the folder, newest first.
pub(crate) fn list(investigations: &Path) -> Result<Vec<InvestigationInfo>, ProjectError> {
    /// The rest of the file may be long, or from a newer version.
    #[derive(Deserialize)]
    struct About {
        info: InvestigationInfo,
    }
    let fail = |error: io::Error| ProjectError::new(investigations, error);
    let mut found = Vec::new();
    for entry in fs::read_dir(investigations).map_err(fail)? {
        let file = entry.map_err(fail)?.path().join(ABOUT);
        if !file.is_file() {
            continue;
        }
        match load(&file, |text| toml::from_str::<About>(text)) {
            Ok(about) => found.push(about.info),
            // One damaged investigation must not stop the app from opening.
            Err(error) => eprintln!("skipping an investigation: {error}"),
        }
    }
    found.sort_by_key(|info| std::cmp::Reverse(info.started_us));
    Ok(found)
}

/// An investigation's files, open or finished. Reading never disturbs the engine that is writing
/// them.
pub struct SavedInvestigation {
    pub investigation: Investigation,
    folder: PathBuf,
}

impl SavedInvestigation {
    pub fn read(root: &Path, name: &str) -> Result<Self, ProjectError> {
        let folder = root.join("investigations").join(name);
        let investigation = load(&folder.join(ABOUT), |text| toml::from_str(text))?;
        Ok(Self {
            investigation,
            folder,
        })
    }

    /// What a button would have to send to do what was tried here, as [`press::copy`] works it out.
    pub fn press(&self, id: CanId) -> Result<Sequence, String> {
        let frames = self.frames(0..=u64::MAX);
        let frames = frames.map_err(|error| error.to_string())?;
        press::copy(frames, &self.investigation, id)
    }

    pub fn follow(&self) -> Result<Follower, ProjectError> {
        let path = self.folder.join(FRAMES);
        let file = File::open(&path).map_err(|error| ProjectError::new(&path, error))?;
        Ok(Follower {
            file: BufReader::new(file),
            path,
            whole: 0,
            history: History::default(),
        })
    }

    /// The frames seen between two times, in order. Skips a half-written last line.
    pub fn frames(
        &self,
        between: RangeInclusive<u64>,
    ) -> Result<impl Iterator<Item = TimedFrame> + use<>, ProjectError> {
        let path = self.folder.join(FRAMES);
        let fail = |error: io::Error| ProjectError::new(&path, error);
        let mut file = BufReader::new(File::open(&path).map_err(fail)?);
        seek_to(&mut file, *between.start()).map_err(fail)?;
        Ok(file
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| candump::parse_line(&line))
            .skip_while({
                let from_us = *between.start();
                move |frame| frame.at_us < from_us
            })
            .take_while(move |frame| frame.at_us <= *between.end()))
    }
}

/// Everything recorded so far, for as long as it keeps growing.
pub struct Follower {
    file: BufReader<File>,
    path: PathBuf,
    /// How much has been read, in whole lines. The last one may still be being written.
    whole: u64,
    history: History,
}

impl Follower {
    /// Reads what is new since the last time.
    pub fn catch_up(&mut self) -> Result<&History, ProjectError> {
        self.read_on()
            .map_err(|error| ProjectError::new(&self.path, error))?;
        Ok(&self.history)
    }

    fn read_on(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.whole))?;
        let mut line = String::new();
        loop {
            line.clear();
            self.file.read_line(&mut line)?;
            let Some(text) = line.strip_suffix('\n') else {
                return Ok(());
            };
            self.whole += line.len() as u64;
            if let Some(frame) = candump::parse_line(text) {
                self.history.add(&frame);
            }
        }
    }
}

/// Moves to shortly before the first frame at this time. Lines are in time order, so halving the
/// file finds the place without reading an hour of traffic to compare ten seconds of it.
fn seek_to(file: &mut (impl BufRead + Seek), from_us: u64) -> io::Result<()> {
    const CLOSE_ENOUGH: u64 = 64 * 1024;
    let (mut before, mut after) = (0, file.seek(SeekFrom::End(0))?);
    while after - before > CLOSE_ENOUGH {
        let middle = before + (after - before) / 2;
        file.seek(SeekFrom::Start(middle))?;
        // Probably landed inside a line, so the one after it is the first whole one.
        file.skip_until(b'\n')?;
        let mut line = String::new();
        file.read_line(&mut line)?;
        match candump::parse_line(line.trim_end()) {
            Some(frame) if frame.at_us < from_us => before = middle,
            _ => after = middle,
        }
    }
    file.seek(SeekFrom::Start(before))?;
    if before > 0 {
        file.skip_until(b'\n')?;
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::investigation::CarKind;
    use cancraft_core::can::{Bus, Frame, Payload};

    #[test]
    fn frames_that_cannot_be_written_are_counted_as_lost() {
        let investigations =
            std::env::temp_dir().join(format!("cancraft-full-{}", std::process::id()));
        fs::create_dir_all(&investigations).unwrap();
        let info = InvestigationInfo {
            name: "full".into(),
            title: "Full".into(),
            goal: String::new(),
            started_us: 1,
            ended_us: None,
            car: CarKind::Real,
        };
        let mut recording = Recording::start(&investigations, info).unwrap();
        let frame = TimedFrame {
            at_us: 5,
            frame: Frame {
                bus: Bus::Kcan,
                id: CanId::new(0x316),
                data: Payload::default(),
            },
            sent: false,
        };
        let disk = std::mem::replace(
            &mut recording.log.as_mut().unwrap().file,
            File::options().append(true).open("/dev/full").unwrap(),
        );
        recording.record(&[frame, frame]);
        assert_eq!(
            (recording.investigation.frames, recording.investigation.lost),
            (0, 2)
        );
        assert!(recording.investigation.problem.is_some());

        recording.log.as_mut().unwrap().file = disk;
        recording.record(&[frame]);
        assert_eq!(
            (recording.investigation.frames, recording.investigation.lost),
            (1, 2)
        );
        assert_eq!(recording.investigation.problem, None);
        let text = fs::read_to_string(investigations.join("full/frames.log")).unwrap();
        assert_eq!(text, "(0.000005) kcan 316#\n");
        fs::remove_dir_all(investigations).unwrap();
    }

    #[test]
    fn a_line_still_being_written_is_read_once_it_is_whole() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FRAMES);
        let mut log = File::create(&path).unwrap();
        let mut follower = Follower {
            file: BufReader::new(File::open(&path).unwrap()),
            path,
            whole: 0,
            history: History::default(),
        };
        let mut read = |text: &str| {
            log.write_all(text.as_bytes()).unwrap();
            let history = follower.catch_up().unwrap();
            history.values(Bus::Kcan, CanId::new(0x316), 0xFF, 0..u64::MAX)
        };
        assert_eq!(read("(0.000005) kcan 316#01\n(0.0000"), [(5, 1)]);
        assert_eq!(read(""), [(5, 1)]);
        assert_eq!(read("06) kcan 316#02\n"), [(5, 1), (6, 2)]);
    }

    #[test]
    fn a_stretch_of_a_long_recording_is_found_without_reading_it_all() {
        let mut log = String::new();
        for number in 0..20_000_u64 {
            let frame = TimedFrame {
                at_us: 1_798_840_000_000_000 + number * 1000,
                frame: Frame {
                    bus: Bus::Fcan,
                    id: CanId::new(0x0C4),
                    data: Payload::new(&number.to_be_bytes()[..(number % 9) as usize]).unwrap(),
                },
                sent: false,
            };
            candump::write_line(&frame, &mut log);
        }
        for number in [0, 1, 7_777, 19_999] {
            let wanted = 1_798_840_000_000_000 + number * 1000;
            let mut file = io::Cursor::new(log.as_bytes());
            seek_to(&mut file, wanted).unwrap();
            let found = file.lines().map(|line| {
                let line = line.unwrap();
                candump::parse_line(&line).expect("only whole lines").at_us
            });
            let skipped = found.take_while(|at_us| *at_us < wanted).count();
            assert!(skipped < 3000, "read {skipped} lines too many");
        }
    }

    #[test]
    fn what_was_recorded_is_known_however_it_was_written() {
        let about = "name = \"lock\"\ntitle = \"Lock\"\nstarted_us = 1\n";
        let car = |more: &str| {
            let info: InvestigationInfo = toml::from_str(&format!("{about}{more}")).unwrap();
            let again: InvestigationInfo =
                toml::from_str(&toml::to_string(&info).unwrap()).unwrap();
            assert_eq!(again, info);
            info.car
        };
        assert_eq!(car(""), CarKind::Real);
        // As it was before there were other fake cars.
        assert_eq!(car("practice = true"), CarKind::Practice);
        assert_eq!(car("car = \"fake\""), CarKind::Fake);
    }
}
