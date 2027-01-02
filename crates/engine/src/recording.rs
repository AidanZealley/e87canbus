//! The open session's folder: `session.toml` for what was said and `frames.log` for what was seen.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write as _};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use cancraft_core::can::TimedFrame;
use cancraft_core::candump;
use serde::Deserialize;

use crate::clock::now_us;
use crate::project::{ProjectError, load, replace};
use crate::session::{Session, SessionInfo};

const ABOUT: &str = "session.toml";
const FRAMES: &str = "frames.log";

/// Ends the session when dropped, so closing the app is a clean ending too.
pub struct Recording {
    folder: PathBuf,
    frames: File,
    /// How much of `frames.log` is whole lines.
    whole: u64,
    session: Session,
    /// Whether frames were missing from the hub's latest status.
    losing: bool,
}

impl Recording {
    /// Fails if the session's folder already exists.
    pub fn start(sessions: &Path, info: SessionInfo) -> io::Result<Self> {
        let folder = sessions.join(&info.name);
        fs::create_dir(&folder)?;
        let recording = Self {
            frames: File::options()
                .append(true)
                .create_new(true)
                .open(folder.join(FRAMES))?,
            folder,
            whole: 0,
            losing: false,
            session: Session {
                info,
                frames: 0,
                lost: 0,
                problem: None,
                approved: Vec::new(),
                entries: Vec::new(),
            },
        };
        recording.save(&recording.session)?;
        Ok(recording)
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Saves before changing anything, so what is shown is always what is on disk.
    pub fn edit<T>(
        &mut self,
        edit: impl FnOnce(&mut Session) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut session = self.session.clone();
        let result = edit(&mut session)?;
        self.save(&session).map_err(|error| error.to_string())?;
        self.session = session;
        Ok(result)
    }

    /// Writes straight to the file with no buffer of our own, so a crash loses nothing.
    pub fn record(&mut self, frames: &[TimedFrame]) {
        let mut lines = String::with_capacity(frames.len() * 48);
        for frame in frames {
            candump::write_line(frame, &mut lines);
        }
        match self.frames.write_all(lines.as_bytes()) {
            Ok(()) => {
                self.whole += lines.len() as u64;
                self.session.frames += frames.len() as u64;
                self.session.problem = None;
            }
            Err(error) => {
                // Part of a line may have been written. The next batch must start on a new one.
                let _ = self.frames.set_len(self.whole);
                self.session.lost += frames.len() as u64;
                self.session.problem = Some(format!("frames are not being saved: {error}"));
            }
        }
    }

    /// Adds up frames that never reached this computer. Call it for every hub status, with zero
    /// when all is well. Returns whether a new bad spell has just begun.
    pub fn lost(&mut self, frames: u64) -> bool {
        let was_losing = std::mem::replace(&mut self.losing, frames > 0);
        self.session.lost += frames;
        self.losing && !was_losing
    }

    fn save(&self, session: &Session) -> io::Result<()> {
        let text = toml::to_string_pretty(session).map_err(io::Error::other)?;
        replace(&self.folder.join(ABOUT), &text)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let ended = match self.session.info.ended_us {
            Some(_) => Ok(()),
            None => self.edit(|session| {
                session.end(now_us());
                Ok(())
            }),
        };
        if let Err(error) = ended.and(self.frames.sync_data().map_err(|it| it.to_string())) {
            eprintln!("could not finish {}: {error}", self.folder.display());
        }
    }
}

/// Every session in the folder, newest first.
pub(crate) fn list(sessions: &Path) -> Result<Vec<SessionInfo>, ProjectError> {
    /// The rest of the file may be long, or from a newer version.
    #[derive(Deserialize)]
    struct About {
        info: SessionInfo,
    }
    let fail = |error: io::Error| ProjectError::new(sessions, error);
    let mut found = Vec::new();
    for entry in fs::read_dir(sessions).map_err(fail)? {
        let file = entry.map_err(fail)?.path().join(ABOUT);
        if !file.is_file() {
            continue;
        }
        match load(&file, |text| toml::from_str::<About>(text)) {
            Ok(about) => found.push(about.info),
            // One damaged session must not stop the app from opening.
            Err(error) => eprintln!("skipping a session: {error}"),
        }
    }
    found.sort_by_key(|info| std::cmp::Reverse(info.started_us));
    Ok(found)
}

/// A session's files, open or finished. Reading never disturbs the engine that is writing them.
pub struct SavedSession {
    pub session: Session,
    folder: PathBuf,
}

impl SavedSession {
    pub fn read(root: &Path, name: &str) -> Result<Self, ProjectError> {
        let folder = root.join("sessions").join(name);
        let session = load(&folder.join(ABOUT), |text| toml::from_str(text))?;
        Ok(Self { session, folder })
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
    use cancraft_core::can::{Bus, CanId, Frame, Payload};

    #[test]
    fn frames_that_cannot_be_written_are_counted_as_lost() {
        let sessions = std::env::temp_dir().join(format!("cancraft-full-{}", std::process::id()));
        fs::create_dir_all(&sessions).unwrap();
        let info = SessionInfo {
            name: "full".into(),
            title: "Full".into(),
            goal: String::new(),
            started_us: 1,
            ended_us: None,
        };
        let mut recording = Recording::start(&sessions, info).unwrap();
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
            &mut recording.frames,
            File::options().append(true).open("/dev/full").unwrap(),
        );
        recording.record(&[frame, frame]);
        assert_eq!((recording.session.frames, recording.session.lost), (0, 2));
        assert!(recording.session.problem.is_some());

        recording.frames = disk;
        recording.record(&[frame]);
        assert_eq!((recording.session.frames, recording.session.lost), (1, 2));
        assert_eq!(recording.session.problem, None);
        let text = fs::read_to_string(sessions.join("full/frames.log")).unwrap();
        assert_eq!(text, "(0.000005) kcan 316#\n");
        fs::remove_dir_all(sessions).unwrap();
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
}
