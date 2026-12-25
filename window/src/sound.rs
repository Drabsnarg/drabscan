//! Sound on its way from FFmpeg to the loudspeaker. What the loudspeaker has
//! taken is also the clock that the picture follows.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::collections::VecDeque;
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Left and right.
type Pair = [f32; 2];

#[derive(Default)]
struct State {
    waiting: VecDeque<Pair>,
    /// Goes up with every new start, so that a reader of the old one stops.
    turn: u64,
    finished: bool,
    running: bool,
    volume: f32,
    /// Pairs the loudspeaker has taken since the start.
    played: u64,
    /// Seconds between taking a pair and hearing it.
    delay: f64,
    lost: bool,
}

/// The queue between the reader and the loudspeaker.
#[derive(Default)]
pub struct Tap {
    state: Mutex<State>,
    room: Condvar,
}

impl Tap {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Empties the queue for a new start, and gives the turn its reader has.
    pub fn restart(&self) -> u64 {
        let mut state = self.state();
        state.waiting.clear();
        state.turn += 1;
        state.finished = false;
        state.running = false;
        state.played = 0;
        self.room.notify_all();
        state.turn
    }

    pub fn run(&self, running: bool) {
        self.state().running = running;
    }

    pub fn volume(&self, volume: f32) {
        self.state().volume = volume;
    }

    /// Whether there is something to hear, or never will be again.
    pub fn ready(&self) -> bool {
        let state = self.state();
        state.finished || !state.waiting.is_empty()
    }

    /// Whether everything was heard.
    pub fn over(&self) -> bool {
        let state = self.state();
        state.finished && state.waiting.is_empty()
    }

    fn lost(&self) -> bool {
        self.state().lost
    }

    /// Seconds of sound heard since the start.
    fn heard(&self, rate: u32) -> f64 {
        let state = self.state();
        (state.played as f64 / f64::from(rate) - state.delay).max(0.0)
    }

    /// Takes in pairs of little-endian floats until they end or a new start.
    /// About a second waits in the queue at most.
    pub fn take_in(&self, turn: u64, most: usize, mut from: impl Read) {
        let mut bytes = [0u8; 8 * 1024];
        let mut held = 0;
        loop {
            let read = match from.read(&mut bytes[held..]) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let full = held + read;
            let whole = full - full % 8;
            let mut state = self.state();
            while state.turn == turn && state.waiting.len() >= most {
                state = self.room.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.turn != turn {
                return;
            }
            state.waiting.extend(bytes[..whole].as_chunks::<8>().0.iter().map(|b| {
                [[b[0], b[1], b[2], b[3]], [b[4], b[5], b[6], b[7]]].map(f32::from_le_bytes)
            }));
            drop(state);
            bytes.copy_within(whole..full, 0);
            held = full - whole;
        }
        let mut state = self.state();
        if state.turn == turn {
            state.finished = true;
        }
    }

    /// Fills what the loudspeaker asks for. Time passes only for what is heard,
    /// so when the reader falls behind, the picture waits for the sound. After
    /// the end of the sound it goes on in silence.
    fn give<T: SizedSample + FromSample<f32>>(&self, out: &mut [T], channels: usize, delay: f64) {
        let mut state = self.state();
        state.delay = delay;
        for frame in out.chunks_mut(channels.max(1)) {
            let mut pair = [0.0; 2];
            if state.running {
                match state.waiting.pop_front() {
                    Some(next) => {
                        pair = next.map(|s| (s * state.volume).clamp(-1.0, 1.0));
                        state.played += 1;
                    }
                    None if state.finished => state.played += 1,
                    None => {}
                }
            }
            if let [only] = frame {
                *only = T::from_sample((pair[0] + pair[1]) / 2.0);
                continue;
            }
            for (at, sample) in frame.iter_mut().enumerate() {
                *sample = T::from_sample(pair.get(at).copied().unwrap_or(0.0));
            }
        }
        self.room.notify_all();
    }
}

/// The loudspeaker the system uses by default.
pub struct Speaker {
    pub tap: Arc<Tap>,
    pub rate: u32,
    _stream: cpal::Stream,
}

impl Speaker {
    /// `None` when there is none, or when it does not start.
    pub fn open() -> Option<Speaker> {
        let device = cpal::default_host().default_output_device()?;
        let offered = device.default_output_config().ok()?;
        let config = offered.config();
        let tap = Arc::new(Tap::default());
        let stream = match offered.sample_format() {
            SampleFormat::F32 => stream::<f32>(&device, config, &tap),
            SampleFormat::I16 => stream::<i16>(&device, config, &tap),
            SampleFormat::I32 => stream::<i32>(&device, config, &tap),
            _ => None,
        }?;
        stream.play().ok()?;
        Some(Speaker { tap, rate: config.sample_rate, _stream: stream })
    }

    pub fn heard(&self) -> f64 {
        self.tap.heard(self.rate)
    }

    /// Whether it went away, as when headphones are unplugged.
    pub fn lost(&self) -> bool {
        self.tap.lost()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // Lets a reader go that waits for room.
        self.tap.restart();
    }
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    tap: &Arc<Tap>,
) -> Option<cpal::Stream> {
    let (mine, theirs) = (tap.clone(), tap.clone());
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let times = info.timestamp();
                let delay = times.playback.duration_since(times.callback).as_secs_f64();
                mine.give(out, channels, delay.min(0.5));
            },
            move |error| {
                use cpal::ErrorKind::{DeviceNotAvailable, StreamInvalidated};
                if matches!(error.kind(), DeviceNotAvailable | StreamInvalidated) {
                    theirs.state().lost = true;
                }
            },
            None,
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(count: usize) -> Vec<u8> {
        (0..count).flat_map(|_| [0.5f32, -0.5]).flat_map(f32::to_le_bytes).collect()
    }

    #[test]
    fn time_passes_only_for_sound_that_was_heard() {
        let tap = Tap::default();
        tap.volume(1.0);
        let turn = tap.restart();
        let mut out = [9.0f32; 20];
        tap.give(&mut out, 2, 0.0);
        assert_eq!(out, [0.0; 20], "silent until it runs");
        tap.run(true);
        tap.give(&mut out, 2, 0.0);
        assert_eq!(tap.heard(10), 0.0, "nothing has come yet");
        assert!(!tap.ready());
        tap.take_in(turn, 100, &pairs(5)[..]);
        assert!(tap.ready() && !tap.over());
        tap.give(&mut out, 2, 0.0);
        assert_eq!(out[..4], [0.5, -0.5, 0.5, -0.5]);
        assert_eq!(out[10..], [0.0; 10]);
        assert!(tap.over());
        assert_eq!(tap.heard(10), 1.0, "after the end, silence counts too");
    }

    #[test]
    fn one_loudspeaker_gets_both_sides_and_many_get_two() {
        let tap = Tap::default();
        tap.volume(0.5);
        let turn = tap.restart();
        tap.take_in(turn, 100, &pairs(2)[..]);
        tap.run(true);
        let mut one = [9.0f32; 1];
        tap.give(&mut one, 1, 0.0);
        assert_eq!(one, [0.0]);
        let mut six = [9.0f32; 6];
        tap.give(&mut six, 6, 0.0);
        assert_eq!(six, [0.25, -0.25, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_full_queue_holds_the_reader_until_a_new_start() {
        let tap = Arc::new(Tap::default());
        let turn = tap.restart();
        let mine = tap.clone();
        let reader = std::thread::spawn(move || mine.take_in(turn, 10, &pairs(100_000)[..]));
        while !tap.ready() {
            std::thread::yield_now();
        }
        assert!(!reader.is_finished());
        tap.restart();
        reader.join().unwrap();
        assert!(!tap.ready(), "the old sound is gone");
    }
}
