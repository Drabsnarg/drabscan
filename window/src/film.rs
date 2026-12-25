//! One film or sound file being played: FFmpeg turns it into plain pictures and
//! sound, and this decides which picture is due.

use crate::ffmpeg::Ffmpeg;
use crate::sound::Speaker;
use drabscan::text::printable;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Larger pictures are made to fit this, which keeps memory and the pipe small.
const LARGEST: (f64, f64) = (1280.0, 720.0);
/// Pictures waiting to be shown.
const AHEAD: usize = 8;
const FASTEST: f64 = 60.0;
/// Not drawn for this long, the window was out of sight.
const AWAY: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(30);

/// What there is to play in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct About {
    pub video: Option<Video>,
    /// A name for each sound track.
    pub sounds: Vec<String>,
    /// In seconds, if the file says so.
    pub length: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    /// As it is shown, not as it is stored.
    pub width: usize,
    pub height: usize,
    /// Pictures in a number of seconds.
    rate: (u32, u32),
    interlaced: bool,
    /// Whether to take the colours for HD ones, as the file does not say.
    assume_hd: bool,
}

impl Video {
    pub fn rate(&self) -> f64 {
        f64::from(self.rate.0) / f64::from(self.rate.1)
    }

    fn filter(&self) -> String {
        let weave = if self.interlaced { "yadif=deint=interlaced," } else { "" };
        let colours = if self.assume_hd { ":in_color_matrix=bt709" } else { "" };
        let ((per, seconds), (w, h)) = (self.rate, (self.width, self.height));
        format!("{weave}fps={per}/{seconds},scale={w}:{h}{colours}")
    }
}

/// Ends the look into a file, from the thread of the window. It ends the program
/// itself, since the window may be closing and take every thread with it.
#[derive(Default)]
pub struct Stop {
    asked: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Stop {
    pub fn stop(&self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        self.asked.store(true, Ordering::Relaxed);
        if let Some(child) = child.take() {
            put_down(child);
        }
    }

    /// Takes in a program that was started, to end it if it comes too late.
    fn watch(&self, child: Child) {
        *self.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        if self.asked.load(Ordering::Relaxed) {
            self.stop();
        }
    }

    /// Whether the program ended by itself. `None` if it was ended.
    fn ended(&self) -> Option<bool> {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        child.as_mut().map(|child| !matches!(child.try_wait(), Ok(None)))
    }
}

const QUESTIONS: &str = "stream=codec_type,codec_name,width,height,sample_aspect_ratio,\
    avg_frame_rate,r_frame_rate,field_order,color_space,channels:stream_disposition=attached_pic:\
    stream_tags=language:stream_side_data=rotation:format=duration";

/// Asks what is in a file. Gives up once `stop` says so.
pub fn look(tools: &Ffmpeg, file: &Path, stop: &Stop) -> Result<About, String> {
    let mut command = tools.ffprobe(&["-show_entries", QUESTIONS, "-of", "flat"], file);
    let mut child = command.spawn().map_err(|e| format!("FFmpeg did not start: {e}"))?;
    let gather = |from: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(from) = from {
                let _ = from.take(1 << 20).read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let said = gather(child.stdout.take().map(|o| Box::new(o) as _));
    let complaint = gather(child.stderr.take().map(|o| Box::new(o) as _));
    stop.watch(child);
    let start = Instant::now();
    while stop.ended() == Some(false) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(10));
    }
    if stop.ended() != Some(true) {
        stop.stop();
        return Err("the file took too long to answer".into());
    }
    let about = read_about(&said.join().unwrap_or_default());
    if about.video.is_none() && about.sounds.is_empty() {
        let complaint = complaint.join().unwrap_or_default();
        return Err(reason(&complaint).unwrap_or("there is no picture or sound in it".into()));
    }
    Ok(about)
}

/// The first thing FFmpeg complained of, without the address in front of it.
fn reason(complaint: &str) -> Option<String> {
    let line = complaint.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = match line.split_once("] ") {
        Some((from, rest)) if from.starts_with('[') => rest,
        _ => line,
    };
    // The words may come from the file.
    Some(printable(line.as_bytes()).chars().take(200).collect())
}

fn read_about(answers: &str) -> About {
    let mut streams: Vec<HashMap<&str, &str>> = Vec::new();
    let mut length = None;
    for line in answers.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim_matches('"');
        if key == "format.duration" {
            length = value.parse().ok().filter(|l: &f64| l.is_finite() && *l > 0.0);
        }
        let Some((at, key)) = key.strip_prefix("streams.stream.").and_then(|k| k.split_once('.'))
        else {
            continue;
        };
        let Ok(at) = at.parse::<usize>() else { continue };
        if at > 1000 {
            continue;
        }
        if streams.len() <= at {
            streams.resize_with(at + 1, HashMap::new);
        }
        // `side_data_list.side_data.0.rotation` and the like.
        let key = if key.ends_with(".rotation") { "rotation" } else { key };
        streams[at].insert(key, value);
    }
    let kind = |s: &HashMap<&str, &str>, kind| s.get("codec_type") == Some(&kind);
    let video = streams
        .iter()
        .filter(|s| kind(s, "video") && s.get("disposition.attached_pic") != Some(&"1"))
        .find_map(read_video);
    let sounds = streams.iter().filter(|s| kind(s, "audio")).enumerate().map(|(at, s)| {
        let channels = match s.get("channels") {
            Some(&"1") => ", mono".into(),
            Some(&"2") => ", stereo".into(),
            Some(count) => format!(", {count} channels"),
            None => String::new(),
        };
        let language = s.get("tags.language").filter(|l| **l != "und");
        let language = language.map_or(String::new(), |l| {
            let short: String = l.chars().take(12).collect();
            format!(", {}", printable(short.as_bytes()))
        });
        format!("Track {}{channels}{language}", at + 1)
    });
    About { video, sounds: sounds.collect(), length }
}

fn read_video(stream: &HashMap<&str, &str>) -> Option<Video> {
    let number = |key| stream.get(key)?.parse::<f64>().ok().filter(|n| n.is_finite());
    let ratio = |key: &str, between| {
        let (a, b) = stream.get(key)?.split_once(between)?;
        let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
        (a > 0 && b > 0).then_some((a, b))
    };
    let (stored, high) = (number("width")?, number("height")?);
    if stored < 1.0 || high < 1.0 {
        return None;
    }
    let (across, down) = ratio("sample_aspect_ratio", ':').unwrap_or((1, 1));
    let mut size = (stored * f64::from(across) / f64::from(down), high);
    // FFmpeg turns the picture the way the file asks for.
    if (number("rotation").unwrap_or(0.0) / 90.0).round() as i64 % 2 != 0 {
        size = (size.1, size.0);
    }
    let fit = (LARGEST.0 / size.0).min(LARGEST.1 / size.1).min(1.0);
    let whole = |side: f64| (side * fit).round().max(1.0) as usize;
    let rate = ratio("avg_frame_rate", '/').or(ratio("r_frame_rate", '/')).unwrap_or((25, 1));
    let speed = f64::from(rate.0) / f64::from(rate.1);
    let rate = if speed > FASTEST { (60, 1) } else { rate };
    let says = |key: &str, plain: &[&str]| stream.get(key).is_some_and(|v| !plain.contains(v));
    Some(Video {
        width: whole(size.0),
        height: whole(size.1),
        rate,
        interlaced: says("field_order", &["progressive", "unknown"]),
        assume_hd: !says("color_space", &["unknown"]) && high >= 720.0,
    })
}

/// A picture as rows of red, green and blue.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// FFmpeg turning the file into pictures, from one point on.
struct Reel {
    child: Option<Child>,
    coming: Receiver<Picture>,
    next: Option<Picture>,
    /// The number of the picture in `next`, or of the one to come.
    at: u64,
    over: bool,
    complaint: Arc<Mutex<String>>,
}

impl Reel {
    fn start(tools: &Ffmpeg, file: &Path, video: &Video, at: u64) -> Result<Reel, String> {
        // A little before the picture, so that rounding cannot skip it.
        let from = seconds((at as f64 - 0.25).max(0.0) / video.rate());
        let mut command = tools.ffmpeg(&["-ss", &from], file);
        command.args(["-map", "0:V:0", "-an", "-sn", "-dn", "-vf", &video.filter()]);
        command.args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]);
        Reel::run(command, (video.width, video.height), at)
    }

    /// Takes pictures of a size from a program, the first one numbered `at`.
    fn run(mut command: Command, size: (usize, usize), at: u64) -> Result<Reel, String> {
        let mut child = command.spawn().map_err(|e| format!("FFmpeg did not start: {e}"))?;
        let complaint = Arc::new(Mutex::new(String::new()));
        let (from, wrong) = (child.stdout.take(), child.stderr.take());
        let (send, coming) = sync_channel(AHEAD);
        let (width, height) = size;
        let mine = complaint.clone();
        // A damaged film is complained of without end. All of it has to be taken
        // away, or FFmpeg stops for lack of room.
        let grumbling = std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut wrong) = wrong {
                let _ = wrong.by_ref().take(4096).read_to_end(&mut text);
                let _ = std::io::copy(&mut wrong, &mut std::io::sink());
            }
            String::from_utf8_lossy(&text).into_owned()
        });
        std::thread::spawn(move || {
            let Some(mut from) = from else { return };
            loop {
                let mut rgb = vec![0; width * height * 3];
                if from.read_exact(&mut rgb).is_err() {
                    break;
                }
                if send.send(Picture { width, height, rgb }).is_err() {
                    return;
                }
            }
            // Only now is it known whether FFmpeg had something to say.
            *mine.lock().unwrap_or_else(|e| e.into_inner()) = grumbling.join().unwrap_or_default();
        });
        Ok(Reel { child: Some(child), coming, next: None, at, over: false, complaint })
    }

    fn look_ahead(&mut self) {
        if self.next.is_none() && !self.over {
            match self.coming.try_recv() {
                Ok(picture) => self.next = Some(picture),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.over = true,
            }
        }
    }

    fn take(&mut self) -> Option<(u64, Picture)> {
        self.look_ahead();
        let picture = self.next.take()?;
        self.at += 1;
        Some((self.at - 1, picture))
    }
}

impl Drop for Reel {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            put_down(child);
        }
    }
}

/// Ends a program without making the window wait for it.
fn put_down(mut child: Child) {
    let _ = child.kill();
    std::thread::spawn(move || child.wait());
}

/// FFmpeg turning the file into sound for the loudspeaker.
struct Track(Option<Child>);

impl Track {
    fn start(
        tools: &Ffmpeg,
        file: &Path,
        track: usize,
        at: f64,
        to: &Speaker,
    ) -> std::io::Result<Track> {
        let turn = to.tap.restart();
        let mut command = tools.ffmpeg(&["-ss", &seconds(at)], file);
        command.args(["-map", &format!("0:a:{track}"), "-vn", "-sn", "-dn"]);
        command.args(["-ac", "2", "-ar", &to.rate.to_string(), "-f", "f32le", "pipe:1"]);
        command.stderr(std::process::Stdio::null());
        let mut child = command.spawn()?;
        if let Some(from) = child.stdout.take() {
            let (tap, most) = (to.tap.clone(), to.rate as usize);
            std::thread::spawn(move || tap.take_in(turn, most, from));
        }
        Ok(Track(Some(child)))
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        if let Some(child) = self.0.take() {
            put_down(child);
        }
    }
}

fn seconds(at: f64) -> String {
    format!("{at:.6}")
}

/// A clock for when there is no sound to go by.
#[derive(Default)]
struct Wall {
    gone: f64,
    since: Option<Instant>,
}

impl Wall {
    fn now(&self) -> f64 {
        self.gone + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
    }

    fn run(&mut self, running: bool) {
        if running && self.since.is_none() {
            self.since = Some(Instant::now());
        } else if !running {
            self.gone = self.now();
            self.since = None;
        }
    }
}

pub struct Film {
    tools: Ffmpeg,
    file: PathBuf,
    pub about: About,
    reel: Option<Reel>,
    track: Option<Track>,
    speaker: Option<Speaker>,
    pub sound: usize,
    volume: f32,
    wall: Wall,
    /// Where the reel and the track were started, in seconds.
    start: f64,
    /// The number of the picture on screen.
    shown: Option<u64>,
    playing: bool,
    ended: bool,
    /// Whether single steps left the sound behind.
    stepped: bool,
    /// When the window was last drawn.
    drawn: Instant,
}

impl Film {
    pub fn new(tools: Ffmpeg, file: PathBuf, about: About, volume: f32) -> Result<Film, String> {
        let speaker = if about.sounds.is_empty() { None } else { Speaker::open() };
        if about.video.is_none() && speaker.is_none() {
            return Err("it holds only sound, and no loudspeaker was found".into());
        }
        let mut film = Film {
            tools,
            file,
            about,
            reel: None,
            track: None,
            speaker,
            sound: 0,
            volume,
            wall: Wall::default(),
            start: 0.0,
            shown: None,
            playing: true,
            ended: false,
            stepped: false,
            drawn: Instant::now(),
        };
        film.seek(0.0)?;
        Ok(film)
    }

    /// Whether the sound of the file can be heard.
    pub fn audible(&self) -> bool {
        self.track.is_some()
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Whether something is still on its way to the screen.
    fn waiting(&self) -> bool {
        self.reel.as_ref().is_some_and(|r| self.shown.is_none() && !r.over)
    }

    /// How long the window can rest before `tick` has something new for it.
    pub fn rest(&self) -> Option<Duration> {
        if !self.playing {
            return self.waiting().then_some(Duration::from_millis(10));
        }
        let (Some(reel), Some(video)) = (&self.reel, &self.about.video) else {
            return Some(Duration::from_millis(100));
        };
        if reel.next.is_none() {
            return Some(Duration::from_millis(if reel.over { 20 } else { 5 }));
        }
        let due = reel.at as f64 / video.rate() - self.now();
        Some(Duration::from_secs_f64(due.clamp(0.001, 0.1)))
    }

    /// The number of the picture on screen, counted from 0.
    pub fn picture(&self) -> Option<u64> {
        self.shown
    }

    /// Where in the film it is, in seconds.
    pub fn position(&self) -> f64 {
        match (&self.about.video, self.shown) {
            (Some(video), Some(shown)) => shown as f64 / video.rate(),
            (Some(_), None) => self.start,
            (None, _) => self.now().min(self.about.length.unwrap_or(f64::MAX)),
        }
    }

    fn now(&self) -> f64 {
        let gone = match (&self.speaker, &self.track) {
            (Some(speaker), Some(_)) => speaker.heard(),
            _ => self.wall.now(),
        };
        self.start + gone
    }

    /// Starts over from a point in the film, playing or not as before.
    pub fn seek(&mut self, to: f64) -> Result<(), String> {
        let to = to.clamp(0.0, self.about.length.unwrap_or(f64::MAX));
        (self.reel, self.track) = (None, None);
        (self.shown, self.ended, self.stepped) = (None, false, false);
        self.wall = Wall::default();
        self.start = to;
        if let Some(video) = &self.about.video {
            let last = self.about.length.map(|l| ((l * video.rate()).round() as u64).max(1) - 1);
            let at = ((to * video.rate()).round() as u64).min(last.unwrap_or(u64::MAX));
            self.start = at as f64 / video.rate();
            self.reel = Some(Reel::start(&self.tools, &self.file, video, at)?);
        }
        if let Some(speaker) = &self.speaker {
            speaker.tap.volume(self.volume);
            let (tools, file) = (&self.tools, &self.file);
            // Without its sound a film still plays.
            self.track = Track::start(tools, file, self.sound, self.start, speaker).ok();
        }
        Ok(())
    }

    pub fn play(&mut self, playing: bool) -> Result<(), String> {
        self.playing = playing;
        if playing && self.ended {
            self.seek(0.0)?;
        } else if playing && self.stepped {
            self.seek(self.position())?;
        }
        Ok(())
    }

    /// Stops, and goes one picture on or back. `None` if there is nothing to show yet.
    pub fn step(&mut self, forward: bool) -> Result<Option<Picture>, String> {
        self.playing = false;
        self.run(false);
        let (Some(shown), Some(video)) = (self.shown, &self.about.video) else { return Ok(None) };
        if !forward {
            let to = shown.saturating_sub(1) as f64 / video.rate();
            self.seek(to)?;
            return Ok(None);
        }
        let Some((at, picture)) = self.reel.as_mut().and_then(Reel::take) else { return Ok(None) };
        self.shown = Some(at);
        self.stepped = true;
        Ok(Some(picture))
    }

    pub fn volume(&mut self, volume: f32) {
        self.volume = volume;
        if let Some(speaker) = &self.speaker {
            speaker.tap.volume(volume);
        }
    }

    fn run(&mut self, running: bool) {
        match (&self.speaker, &self.track) {
            (Some(speaker), Some(_)) => speaker.tap.run(running),
            _ => self.wall.run(running),
        }
    }

    /// Called for every drawing of the window. Gives the picture that is due, if
    /// it is not on screen yet. When pictures come too slowly, time waits.
    pub fn tick(&mut self) -> Result<Option<Picture>, String> {
        if self.speaker.as_ref().is_some_and(Speaker::lost) {
            // Goes on without sound from where it was.
            self.wall = Wall { gone: (self.now() - self.start).max(0.0), since: None };
            (self.track, self.speaker) = (None, None);
        }
        // A window that is out of sight is not drawn, while the sound goes on. Back
        // in sight, the pictures it missed are passed over.
        let away = std::mem::replace(&mut self.drawn, Instant::now()).elapsed();
        if self.playing && self.shown.is_some() && self.reel.is_some() && away > AWAY {
            self.seek(self.now())?;
        }
        let mut due = None;
        if let Some(reel) = &mut self.reel {
            reel.look_ahead();
        }
        let heard = match (&self.speaker, &self.track) {
            (Some(speaker), Some(_)) => Some((speaker.tap.ready(), speaker.tap.over())),
            _ => None,
        };
        let seen = self.reel.as_ref().is_none_or(|r| r.next.is_some() || r.over);
        self.run(self.playing && seen && heard.is_none_or(|h| h.0));
        let now = self.now();
        if let (Some(reel), Some(video)) = (&mut self.reel, &self.about.video) {
            loop {
                reel.look_ahead();
                let late = self.playing && reel.at as f64 / video.rate() <= now;
                if reel.next.is_none() || !(self.shown.is_none() || late) {
                    break;
                }
                if let Some((at, picture)) = reel.take() {
                    self.shown = Some(at);
                    due = Some(picture);
                }
            }
            if reel.over && self.shown.is_none() {
                // Past the last picture, or FFmpeg cannot read this one.
                let complaint = reel.complaint.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(reason) = reason(&complaint) {
                    return Err(reason);
                }
            }
        }
        let shown_all = self.reel.as_ref().is_none_or(|r| r.over && r.next.is_none());
        // The last picture stays for as long as the others did.
        let last = match (&self.about.video, self.shown) {
            (Some(video), Some(shown)) => (shown + 1) as f64 / video.rate(),
            _ => self.start,
        };
        if self.playing && shown_all && heard.is_none_or(|h| h.1) && now >= last - 0.001 {
            (self.playing, self.ended) = (false, true);
            self.run(false);
        }
        Ok(due)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ffprobe_says_is_understood() {
        let about = read_about(
            "streams.stream.0.codec_type=\"video\"\n\
             streams.stream.0.width=1440\n\
             streams.stream.0.height=1080\n\
             streams.stream.0.sample_aspect_ratio=\"4:3\"\n\
             streams.stream.0.field_order=\"tt\"\n\
             streams.stream.0.color_space=\"unknown\"\n\
             streams.stream.0.avg_frame_rate=\"30000/1001\"\n\
             streams.stream.1.codec_type=\"audio\"\n\
             streams.stream.1.channels=1\n\
             streams.stream.1.tags.language=\"eng\"\n\
             format.duration=\"12.500000\"\n",
        );
        let video = about.video.unwrap();
        assert_eq!((video.width, video.height), (1280, 720), "shown wide, and made to fit");
        assert_eq!(
            video.filter(),
            "yadif=deint=interlaced,fps=30000/1001,scale=1280:720:in_color_matrix=bt709"
        );
        assert_eq!(about.sounds, ["Track 1, mono, eng"]);
        assert_eq!(about.length, Some(12.5));
    }

    #[test]
    fn a_phone_film_stands_upright_and_a_cover_is_no_film() {
        let phone = "streams.stream.0.codec_type=\"video\"\nstreams.stream.0.width=640\n\
            streams.stream.0.height=360\nstreams.stream.0.avg_frame_rate=\"240/1\"\n\
            streams.stream.0.side_data_list.side_data.0.rotation=-90\n";
        let video = read_about(phone).video.unwrap();
        assert_eq!((video.width, video.height), (360, 640));
        assert_eq!(video.rate(), 60.0);
        let cover = format!("{phone}streams.stream.0.disposition.attached_pic=1\n");
        assert_eq!(read_about(&cover).video, None);
    }

    #[test]
    fn nonsense_gives_nothing_to_play() {
        for text in ["", "=", "streams.stream.x.width=1", "streams.stream.99999999.width=1"] {
            assert_eq!(read_about(text), About { video: None, sounds: vec![], length: None });
        }
        let odd = "streams.stream.0.codec_type=\"video\"\nstreams.stream.0.width=1\n\
            streams.stream.0.height=100000\nstreams.stream.0.avg_frame_rate=\"0/0\"\n";
        let video = read_about(odd).video.unwrap();
        assert_eq!((video.width, video.height, video.rate()), (1, 720, 25.0));
    }

    /// Needs FFmpeg, so it is skipped where there is none, unless the checks on
    /// GitHub promise one.
    fn tools() -> Option<Ffmpeg> {
        let found = Ffmpeg::find();
        assert!(found.is_some() || std::env::var_os("DRABSCAN_NEEDS_FFMPEG").is_none());
        found
    }

    /// Ten pictures, each lighter than the one before.
    fn steps(folder: &Path) -> PathBuf {
        let file = folder.join("it's 100% -a.mkv");
        let grey = "color=black:size=64x36:rate=10,format=gray,geq=lum='20+N*20'";
        let mut make = Command::new("ffmpeg");
        make.args(["-f", "lavfi", "-i", grey, "-frames:v", "10", "-c:v", "ffv1"]).arg(&file);
        assert!(make.output().unwrap().status.success());
        file
    }

    fn film(tools: &Ffmpeg, file: &Path) -> Film {
        let mut about = look(tools, file, &Stop::default()).unwrap();
        // Tests make no noise.
        about.sounds.clear();
        Film::new(tools.clone(), file.into(), about, 0.0).unwrap()
    }

    /// The step that a picture shows, by its brightness.
    fn read(picture: &Picture) -> u64 {
        let grey = f64::from(picture.rgb[picture.rgb.len() / 2]);
        ((grey - 20.0) / 20.0).round() as u64
    }

    fn next(film: &mut Film) -> Picture {
        for _ in 0..1000 {
            if let Some(picture) = film.tick().unwrap() {
                return picture;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no picture came");
    }

    #[test]
    fn seeking_and_stepping_land_on_the_right_picture() {
        let Some(tools) = tools() else { return };
        let keep = tempfile::tempdir().unwrap();
        let mut film = film(&tools, &steps(keep.path()));
        film.play(false).unwrap();
        assert_eq!(read(&next(&mut film)), 0);
        for at in [7u64, 3, 9, 0] {
            film.seek(at as f64 / 10.0).unwrap();
            assert_eq!(read(&next(&mut film)), at);
            assert_eq!(film.picture(), Some(at));
        }
        film.seek(0.4).unwrap();
        next(&mut film);
        let step = |film: &mut Film| loop {
            if let Some(picture) = film.step(true).unwrap() {
                break picture;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(read(&step(&mut film)), 5);
        assert_eq!(read(&step(&mut film)), 6);
        assert!(film.step(false).unwrap().is_none());
        assert_eq!(read(&next(&mut film)), 5);
        // Beyond the end is the last picture.
        film.seek(99.0).unwrap();
        assert_eq!(read(&next(&mut film)), 9);
    }

    #[test]
    fn it_plays_at_its_own_speed_to_the_end_and_starts_over() {
        let Some(tools) = tools() else { return };
        let keep = tempfile::tempdir().unwrap();
        let mut film = film(&tools, &steps(keep.path()));
        next(&mut film);
        let start = Instant::now();
        while film.playing() {
            film.tick().unwrap();
            assert!(start.elapsed() < Duration::from_secs(20), "it never ended");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(start.elapsed() > Duration::from_millis(900), "too fast");
        assert_eq!(film.picture(), Some(9));
        film.play(true).unwrap();
        assert_eq!(read(&next(&mut film)), 0);
    }

    #[test]
    fn a_window_that_was_away_goes_on_where_the_time_is() {
        let Some(tools) = tools() else { return };
        let keep = tempfile::tempdir().unwrap();
        let mut film = film(&tools, &steps(keep.path()));
        next(&mut film);
        film.drawn -= Duration::from_secs(5);
        film.wall.gone = 0.6;
        // Not the pictures from 1 to 5 on the way there.
        let mut seen = Vec::new();
        while film.playing() {
            seen.extend(film.tick().unwrap().map(|p| read(&p)));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!((6..8).contains(&seen[0]), "{seen:?}");
    }

    #[test]
    fn a_film_full_of_faults_does_not_stop_for_the_complaints() {
        if tools().is_none() {
            return;
        }
        // Says far more than a pipe holds.
        let mut command = Command::new("ffmpeg");
        command.args(["-nostdin", "-loglevel", "trace", "-f", "lavfi"]);
        command.args(["-i", "color=size=16x16:rate=25", "-frames:v", "3000"]);
        command.args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]);
        command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut reel = Reel::run(command, (16, 16), 0).unwrap();
        let start = Instant::now();
        while !reel.over {
            assert!(start.elapsed() < Duration::from_secs(30), "stuck at {}", reel.at);
            if reel.take().is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(reel.at, 3000);
        assert_eq!(reel.complaint.lock().unwrap().len(), 4096);
    }

    #[test]
    fn a_look_that_is_stopped_leaves_nothing_running() {
        let Some(tools) = tools() else { return };
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/h264.mp4");
        let stop = Stop::default();
        stop.stop();
        assert!(look(&tools, &sample, &stop).is_err());
        assert!(stop.child.lock().unwrap().is_none());
    }

    #[test]
    fn words_from_a_file_cannot_do_more_than_be_read() {
        let about = read_about(
            "streams.stream.0.codec_type=\"audio\"\n\
             streams.stream.0.tags.language=\"\u{202e}\u{7}aaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
        );
        assert!(!about.sounds[0].contains(['\u{202e}', '\u{7}']) && about.sounds[0].len() < 60);
        assert!(!reason("[mov @ 0x1] bad\u{1b}[31m").unwrap().contains('\u{1b}'));
    }

    /// The formats that Windows itself does not play are the reason for all this.
    #[test]
    fn professional_formats_give_a_picture() {
        let Some(tools) = tools() else { return };
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        for name in ["prores_hq.mov", "prores_hq.mxf", "dnxhr_lb.mxf", "dv.avi", "h264.mp4"] {
            let mut film = film(&tools, &samples.join(name));
            let picture = next(&mut film);
            assert_eq!(picture.rgb.len(), picture.width * picture.height * 3, "{name}");
        }
    }

    #[test]
    fn a_list_of_other_files_is_refused() {
        let Some(tools) = tools() else { return };
        let keep = tempfile::tempdir().unwrap();
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/h264.ts");
        std::fs::copy(sample, keep.path().join("real.ts")).unwrap();
        for (name, text) in [
            ("list.ts", "#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nreal.ts\n#EXT-X-ENDLIST\n"),
            ("list.mp4", "ffconcat version 1.0\nfile real.ts\n"),
            ("text.mov", "this is not a movie\n"),
        ] {
            let file = keep.path().join(name);
            std::fs::write(&file, text).unwrap();
            assert!(look(&tools, &file, &Stop::default()).is_err(), "{name}");
        }
    }
}
