//! One picture from a video that the system itself cannot draw, such as ProRes
//! or MXF on Windows. An installed FFmpeg takes it, as a program of its own: a
//! file made to do harm meets that program and not drabscan, and one that takes
//! too long is stopped.

use crate::art::Pixels;
use crate::ffmpeg::Ffmpeg;
use drabscan::media::details;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Longer than a large frame on a slow share takes.
const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq, Eq)]
pub enum No {
    /// It is not a video, or not one that can be drawn.
    Picture,
    Ffmpeg,
}

/// A frame from near the start, `side` pixels wide or high at most.
pub fn still(path: &Path, side: u32) -> Result<Pixels, No> {
    // Only for what drabscan itself knows to be a video. This also leaves alone
    // folders, pipes and files that are kept online.
    let about = details::of_file(path).ok().flatten().ok_or(No::Picture)?;
    if about.picture.is_none() {
        return Err(No::Picture);
    }
    let tools = Ffmpeg::find().ok_or(No::Ffmpeg)?;
    // The very first frame is often black or a slate.
    let at = about.seconds.map_or(0.0, |s| (s / 10.0).min(60.0));
    first(at, PATIENCE, |at, patience| frame(&tools, path, at, side, patience)).ok_or(No::Picture)
}

/// The frame at `at`, or the very first one of a file that is shorter than it
/// says, all within `patience`.
fn first(
    at: f64,
    patience: Duration,
    take: impl Fn(f64, Duration) -> Option<Pixels>,
) -> Option<Pixels> {
    let start = Instant::now();
    take(at, patience).or_else(|| {
        let left = patience.checked_sub(start.elapsed()).filter(|left| !left.is_zero())?;
        (at > 0.0).then(|| take(0.0, left)).flatten()
    })
}

fn question(tools: &Ffmpeg, path: &Path, at: f64, side: u32) -> Command {
    let at = format!("{at:.3}");
    // More than 16K, and far less than would fill the memory.
    let before = ["-threads", "2", "-max_pixels", "150000000", "-ss", &at];
    let mut command = tools.ffmpeg(&before, path);
    // As it is meant to look, also where the stored dots are not square.
    let scale = format!(
        "scale=w='if(gte(dar,1),{side},max(2,trunc({side}*dar)))':\
         h='if(gte(dar,1),max(2,trunc({side}/dar)),{side})'"
    );
    command.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &scale]);
    command.args(["-c:v", "ppm", "-pix_fmt", "rgb24", "-f", "image2pipe", "pipe:1"]);
    command
}

fn frame(tools: &Ffmpeg, path: &Path, at: f64, side: u32, patience: Duration) -> Option<Pixels> {
    let mut command = question(tools, path, at, side);
    // Nobody reads its complaints, and a full pipe of them would hold it up.
    command.stderr(std::process::Stdio::null());
    picture(&answer(command, u64::from(side * side * 3 + 64), patience)?, side)
}

/// What a program writes, unless it takes too long. It never outlives this.
fn answer(mut command: Command, most: u64, patience: Duration) -> Option<Vec<u8>> {
    let mut child = command.spawn().ok()?;
    let out = child.stdout.take()?;
    let (send, done) = channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = out.take(most).read_to_end(&mut bytes);
        let _ = send.send(read.is_ok().then_some(bytes));
    });
    let bytes = done.recv_timeout(patience).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    bytes
}

/// Reads a PPM: `P6`, width, height and 255 as text, then three bytes a dot.
fn picture(bytes: &[u8], side: u32) -> Option<Pixels> {
    let mut rest = bytes.strip_prefix(b"P6")?;
    let mut numbers = [0usize; 3];
    for number in &mut numbers {
        rest = rest.trim_ascii_start();
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        *number = std::str::from_utf8(&rest[..digits]).ok()?.parse().ok()?;
        rest = &rest[digits..];
    }
    let [width, height, most] = numbers;
    let sides = 1..=side as usize;
    if !sides.contains(&width) || !sides.contains(&height) || most != 255 {
        return None;
    }
    // One blank, and then the dots.
    let dots = rest.get(1..1 + width * height * 3)?;
    let rgba = dots.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
    Some(Pixels { width, height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }

    #[test]
    fn only_a_whole_picture_of_the_right_size_is_taken() {
        let good = b"P6\n2 1\n255\n\x01\x02\x03\x04\x05\x06";
        let read = picture(good, 640).unwrap();
        assert_eq!((read.width, read.height), (2, 1));
        assert_eq!(read.rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
        assert!(picture(&good[..good.len() - 1], 640).is_none(), "cut off");
        assert!(picture(good, 1).is_none(), "too wide");
        for wrong in [&b""[..], b"P6", b"P5 2 1 255 ......", b"P6 0 1 255 ", b"P6 2 1 65535 "] {
            assert!(picture(wrong, 640).is_none());
        }
        assert!(picture(b"P6 99999999999999999999999 1 255 ", 640).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_hangs_is_stopped() {
        let start = Instant::now();
        let mut command = Command::new("sleep");
        command.arg("30").stdout(std::process::Stdio::piped());
        assert_eq!(answer(command, 10, Duration::from_millis(100)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Every other preview waits for this one, so both tries share one limit.
    #[test]
    fn a_stuck_ffmpeg_is_not_asked_twice() {
        let asked = std::cell::RefCell::new(Vec::new());
        let patience = Duration::from_millis(50);
        let try_with = |takes: Duration| {
            asked.borrow_mut().clear();
            let nothing = first(1.0, patience, |at, _| {
                asked.borrow_mut().push(at);
                std::thread::sleep(takes);
                None
            });
            assert!(nothing.is_none());
            asked.borrow().clone()
        };
        assert_eq!(try_with(patience), [1.0]);
        // One that gives up at once is asked for the start of the file.
        assert_eq!(try_with(Duration::ZERO), [1.0, 0.0]);
    }

    #[test]
    fn sound_and_text_are_never_given_to_ffmpeg() {
        for name in ["tone.wav", "fake.mov", ""] {
            assert_eq!(still(&sample(name), 640).err(), Some(No::Picture), "{name}");
        }
    }

    /// With FFmpeg installed, the formats that systems cannot draw are drawn.
    #[test]
    fn broadcast_formats_are_drawn_where_ffmpeg_is_installed() {
        if Ffmpeg::find().is_none() {
            assert_eq!(still(&sample("camera.mxf"), 640).err(), Some(No::Ffmpeg));
            return;
        }
        for (name, size) in [
            ("camera.mov", (640, 640)),
            ("camera.mxf", (640, 640)),
            ("dnxhd.mov", (640, 360)),
            ("fields.ts", (640, 360)),
            ("hdr.mp4", (640, 640)),
        ] {
            let read = still(&sample(name), 640).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!((read.width, read.height), size, "{name}");
            assert_eq!(read.rgba.len(), read.width * read.height * 4);
        }
    }
}
