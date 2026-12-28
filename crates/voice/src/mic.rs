//! The microphone up to what the others hear of it: its volume, the key that
//! opens or closes it, and the threshold. A call and the microphone test share it.

use crate::audio::{Backend, Stream};
use crate::codec::{FRAME, SAMPLE_RATE};
use crate::engine::EngineConfig;
use crate::ptt::{Does, Follow, Talk};
use model::voice::{MOST_VOLUME, Threshold};
use std::sync::mpsc::{self, Receiver, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Without a frame for this long the microphone is gone.
const STOPPED: Duration = Duration::from_secs(1);

/// A microphone that is open, or on its way to it. With another device a new one
/// takes its place, and nothing comes from the old one any more.
pub(crate) struct Input {
    frames: Receiver<Vec<f32>>,
    trouble: Receiver<String>,
    /// When the last frame came, if one has come since the last trouble.
    heard: Option<Instant>,
    _stream: Box<dyn Stream>,
}

impl Input {
    /// `room` is how many frames may wait.
    pub fn open(backend: &dyn Backend, device: Option<&str>, room: usize) -> Self {
        let (tx, frames) = mpsc::sync_channel(room);
        let (say, trouble) = mpsc::channel();
        let on_frame = move |frame: &[f32]| {
            // If the network side is stuck, drop audio rather than pile it up.
            if let Err(TrySendError::Disconnected(_)) = tx.try_send(frame.to_vec()) {
                tracing::debug!("voice: microphone has nowhere to go");
            }
        };
        Self { _stream: backend.open_input(device, Box::new(on_frame), Box::new(move |why| _ = say.send(why))), frames, trouble, heard: None }
    }

    pub fn next(&mut self) -> Option<Vec<f32>> {
        let frame = self.frames.try_recv().ok()?;
        self.heard = Some(Instant::now());
        Some(frame)
    }

    /// Why there is no sound. A microphone that is unplugged can also stop
    /// without a word.
    pub fn trouble(&mut self) -> Option<String> {
        let stopped = self.heard.is_some_and(|t| t.elapsed() > STOPPED).then(|| "The microphone stopped.".to_string());
        let why = self.trouble.try_iter().last().or(stopped)?;
        self.heard = None;
        Some(why)
    }
}

/// Shuts out what is quieter than the threshold.
struct Gate {
    /// `None` lets everything through.
    limit: Option<f32>,
    /// How far it opens and closes with each sample.
    opens: f32,
    closes: f32,
    /// The square of the sound, evened out.
    power: f32,
    open: f32,
}

impl Gate {
    fn new(threshold: Threshold) -> Self {
        // Steam's numbers: decibels, seconds to close, seconds to open.
        let (limit, closes, opens) = match threshold {
            Threshold::Off => (None, 1.0, 1.0),
            Threshold::Low => (Some(-48.0f32), 0.8, 0.06),
            Threshold::Medium => (Some(-36.0), 0.8, 0.06),
            Threshold::High => (Some(-22.0), 0.8, 0.09),
        };
        let step = |seconds: f32| 1.0 / (seconds * SAMPLE_RATE as f32);
        // A tone that peaks at the limit has half the power of its peak.
        Self { limit: limit.map(|db| 10f32.powf(db / 10.0) / 2.0), opens: step(opens), closes: step(closes), power: 0.0, open: 1.0 }
    }

    fn run(&mut self, pcm: &mut [f32]) {
        /// Seconds over which the loudness is taken.
        const WINDOW: f32 = 0.0025;
        let Some(limit) = self.limit else { return };
        for s in pcm {
            self.power += (*s * *s - self.power) / (WINDOW * SAMPLE_RATE as f32);
            self.open = if self.power < limit { self.open - self.closes } else { self.open + self.opens }.clamp(0.0, 1.0);
            *s *= self.open;
        }
    }
}

/// How loud the microphone is, for the bar of the microphone test. It falls
/// more slowly than it rises.
#[derive(Default)]
pub(crate) struct Level {
    sum: f32,
    frames: usize,
    value: f32,
}

impl Level {
    /// The new level, every third frame.
    pub fn frame(&mut self, pcm: &[f32]) -> Option<f32> {
        self.sum += pcm.iter().map(|s| s * s).sum::<f32>();
        self.frames += 1;
        if self.frames < 3 {
            return None;
        }
        let loud = (self.sum / (3 * FRAME) as f32).sqrt();
        self.value = loud.max(self.value * 0.6) * 1.2;
        (self.sum, self.frames) = (0.0, 0);
        Some(self.value)
    }
}

/// The short sound when the key opens or closes the microphone: two notes, up
/// or down. A clone is the same one.
#[derive(Clone, Default)]
pub(crate) struct Blip(Arc<Mutex<Option<(bool, usize)>>>);

const NOTE: usize = SAMPLE_RATE as usize * 45 / 1000;
const BLIP_VOLUME: f32 = 0.05;

impl Blip {
    pub fn play(&self, opened: bool) {
        *self.0.lock().unwrap() = Some((opened, 0));
    }

    /// Adds it to what the speakers play.
    pub fn mix_into(&self, out: &mut [f32]) {
        let mut playing = self.0.lock().unwrap();
        for s in out {
            let Some((opened, n)) = &mut *playing else { return };
            let hz = if (*n < NOTE) == *opened { 587.0 } else { 880.0 };
            let at = *n % NOTE;
            let fade = (at.min(NOTE - at) as f32 / (NOTE / 4) as f32).min(1.0);
            *s += (at as f32 / SAMPLE_RATE as f32 * hz * std::f32::consts::TAU).sin() * fade * BLIP_VOLUME;
            *n += 1;
            if *n == 2 * NOTE {
                *playing = None;
            }
        }
    }
}

pub(crate) struct Mic {
    gain: f32,
    pub muted: bool,
    threshold: Threshold,
    gate: Gate,
    talk: Talk,
    key: Option<Follow>,
    /// Each time the key went down or up.
    presses: Receiver<bool>,
    sounds: bool,
    pub blip: Blip,
}

impl Mic {
    pub fn new(config: &EngineConfig, backend: &dyn Backend, blip: Blip) -> Self {
        let mut mic = Self {
            gain: 1.0,
            muted: config.muted,
            threshold: config.threshold,
            gate: Gate::new(config.threshold),
            talk: Talk::new(config.mode, false),
            key: None,
            presses: mpsc::channel().1,
            sounds: config.toggle_sound,
            blip,
        };
        mic.tune(config, backend);
        mic
    }

    /// Takes over changed settings.
    pub fn tune(&mut self, config: &EngineConfig, backend: &dyn Backend) {
        self.gain = config.input_gain.clamp(0.0, MOST_VOLUME);
        self.sounds = config.toggle_sound;
        if self.threshold != config.threshold {
            self.threshold = config.threshold;
            self.gate = Gate::new(config.threshold);
        }
        self.talk.set_mode(config.mode);
        if self.key.as_ref().map(Follow::name) != config.key.as_deref() {
            self.key = None; // let go of the old one first
            let (tx, presses) = mpsc::channel();
            self.presses = presses;
            self.key = config.key.as_deref().map(|k| Follow::new(k, backend, move |down| _ = tx.send(down)));
            self.talk = Talk::new(config.mode, self.key.as_ref().is_some_and(|k| k.held));
        }
    }

    /// Does what the key was pressed for. True when that muted or unmuted.
    pub fn keys(&mut self, now: Instant) -> bool {
        let mut toggled = false;
        while let Ok(down) = self.presses.try_recv() {
            let opened = match self.talk.key(down, now) {
                Does::Nothing => continue,
                Does::Opened => true,
                Does::Closed => false,
                Does::ToggleMute => {
                    self.muted = !self.muted;
                    toggled = !toggled;
                    !self.muted
                }
            };
            if self.sounds {
                self.blip.play(opened);
            }
        }
        toggled
    }

    /// One frame as the others hear it.
    pub fn frame(&mut self, pcm: &[f32], now: Instant) -> [f32; FRAME] {
        let mut out = [0f32; FRAME];
        if !self.muted && self.talk.open(now) {
            out.iter_mut().zip(pcm).for_each(|(o, s)| *o = s * self.gain);
        }
        self.gate.run(&mut out);
        out.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
        out
    }

    /// Whether pressing the key can make a sound.
    pub fn may_sound(&self) -> bool {
        self.sounds && self.key.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeSound, tone};
    use model::voice::TalkMode;

    /// The peak of each frame that comes out for a tone that peaks at `db`.
    fn through(gate: &mut Gate, db: f32, frames: usize) -> Vec<f32> {
        let loud = 10f32.powf(db / 20.0) / 0.3; // `tone` peaks at 0.3
        (0..frames)
            .map(|f| {
                let mut pcm: Vec<f32> = tone(f, 1000.0).iter().map(|s| s * loud).collect();
                gate.run(&mut pcm);
                pcm.iter().fold(0f32, |a, s| a.max(s.abs())) / 10f32.powf(db / 20.0)
            })
            .collect()
    }

    #[test]
    fn the_threshold_is_where_steam_has_it() {
        for (threshold, db) in [(Threshold::Low, -48.0), (Threshold::Medium, -36.0), (Threshold::High, -22.0)] {
            let last = |db: f32| *through(&mut Gate::new(threshold), db, 60).last().unwrap();
            assert!(last(db + 2.0) > 0.95, "{threshold:?} lets {} pass", db + 2.0);
            assert_eq!(last(db - 2.0), 0.0, "{threshold:?} shuts {} out", db - 2.0);
        }
        assert!(through(&mut Gate::new(Threshold::Off), -80.0, 60).iter().all(|p| *p > 0.95));
    }

    #[test]
    fn the_gate_closes_slowly_and_opens_fast() {
        for (threshold, opens) in [(Threshold::Medium, 0.06), (Threshold::High, 0.09)] {
            let mut gate = Gate::new(threshold);
            let shut = through(&mut gate, -70.0, 60);
            let seconds = |frames: usize| frames as f32 * 0.02;
            let closed = seconds(shut.iter().position(|p| *p == 0.0).unwrap());
            assert!((closed - 0.8).abs() <= 0.04, "closed after {closed} s");
            let open = seconds(through(&mut gate, -6.0, 60).iter().position(|p| *p > 0.98).unwrap() + 1);
            assert!((open - opens).abs() <= 0.03, "open after {open} s");
        }
    }

    #[test]
    fn the_level_rises_at_once_and_falls_slowly() {
        let mut level = Level::default();
        let mut feed = |loud: f32| (0..3).filter_map(|_| level.frame(&[loud; FRAME])).collect::<Vec<_>>();
        assert_eq!(feed(0.0), [0.0]);
        let up = feed(0.1);
        assert!((up[0] - 0.12).abs() < 0.001, "{up:?}");
        let down = feed(0.0);
        assert!(down[0] > 0.05 && down[0] < up[0], "{down:?}");
    }

    #[test]
    fn the_sounds_are_short_and_quiet_and_differ() {
        let play = |opened| {
            let blip = Blip::default();
            blip.play(opened);
            let mut out = vec![0f32; 3 * NOTE];
            blip.mix_into(&mut out);
            out
        };
        let (up, down) = (play(true), play(false));
        assert_ne!(up, down);
        assert!(up.iter().any(|s| *s > BLIP_VOLUME * 0.9) && up.iter().all(|s| s.abs() <= BLIP_VOLUME));
        assert!(up[2 * NOTE..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_change_of_the_mode_is_taken_over() {
        let now = Instant::now();
        let mut mic = Mic::new(&EngineConfig { threshold: Threshold::Off, ..Default::default() }, &FakeSound::default(), Blip::default());
        assert!(mic.frame(&[0.5; FRAME], now)[0] > 0.4);
        mic.tune(&EngineConfig { threshold: Threshold::Off, mode: TalkMode::PushToTalk, key: Some("F21".into()), input_gain: 9.0, ..Default::default() }, &FakeSound::default());
        assert_eq!(mic.frame(&[0.1; FRAME], now)[0], 0.0);
        crate::ptt::window_key("F21", true);
        assert!(!mic.keys(now), "nothing is muted by it");
        assert!((mic.frame(&[0.1; FRAME], now)[0] - 0.4).abs() < 0.001, "at most four times as loud");
    }

    #[test]
    fn a_new_attempt_knows_that_the_key_is_held() {
        let _alone = crate::testing::KEYBOARD.lock();
        let now = Instant::now();
        let start = |mode| Mic::new(&EngineConfig { threshold: Threshold::Off, mode, key: Some("F16".into()), ..Default::default() }, &FakeSound::default(), Blip::default());
        let first = start(TalkMode::PushToMute);
        crate::ptt::window_key("F16", true);
        assert_eq!(start(TalkMode::PushToMute).frame(&[0.5; FRAME], now)[0], 0.0, "it doesn't open by itself");
        let mut open = start(TalkMode::Open);
        assert!(!open.keys(now) && !open.muted, "that press was an earlier one");
        drop(first);
    }
}
