//! The microphone test of the settings: records what others would hear, shows
//! how loud it is, and plays it back.

use crate::audio::{Backend, Stream};
use crate::codec::{FRAME, SAMPLE_RATE};
use crate::engine::EngineConfig;
use crate::mic::{Blip, Input, Level, Mic};
use model::voice::{MicTest, MicTestOp};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// A recording ends by itself after half a minute, as Steam's does.
pub const LONGEST: usize = 30 * SAMPLE_RATE as usize;

#[derive(Debug, Clone, PartialEq)]
pub enum TestEvent {
    State(MicTest),
    /// How loud the microphone is while it records.
    Level(f32),
    /// The key muted the microphone or opened it again.
    Muted(bool),
    /// The microphone or the speakers don't open.
    Failed(String),
}

pub type OnTest = Box<dyn Fn(TestEvent) + Send>;

enum Control {
    Op(MicTestOp),
    Tune(Box<EngineConfig>),
}

/// A running test. Dropping it ends it, and forgets the recording.
pub struct MicTester(Sender<Control>);

impl MicTester {
    pub fn start(config: EngineConfig, backend: Box<dyn Backend>, on_event: OnTest) -> Self {
        let (control, controls) = mpsc::channel();
        std::thread::Builder::new().name("voice-test".into()).spawn(move || run(config, backend, &controls, &on_event)).expect("starting the microphone test");
        Self(control)
    }

    pub fn op(&self, op: MicTestOp) {
        let _ = self.0.send(Control::Op(op));
    }

    /// Takes over changed settings, except another device.
    pub fn tune(&self, config: EngineConfig) {
        let _ = self.0.send(Control::Tune(Box::new(config)));
    }
}

/// What records: the microphone, and the speakers for the sounds of the key.
struct Recording {
    mic: Mic,
    level: Level,
    input: Input,
    /// The first sound has come.
    began: bool,
    _sounds: Option<Box<dyn Stream>>,
}

impl Recording {
    fn start(config: &EngineConfig, backend: &dyn Backend) -> Self {
        let blip = Blip::default();
        let mic = Mic::new(config, backend, blip.clone());
        let sounds = mic.may_sound().then(|| {
            let play = move |out: &mut [f32]| {
                out.fill(0.0);
                blip.mix_into(out);
            };
            backend.open_output(config.output.as_deref(), Box::new(play), Box::new(|_| {}))
        });
        Self { mic, level: Level::default(), input: Input::open(backend, config.input.as_deref(), 50), began: false, _sounds: sounds }
    }
}

/// What plays: how many samples it has played.
struct Playing {
    at: Arc<AtomicUsize>,
    trouble: Receiver<String>,
    _output: Box<dyn Stream>,
}

impl Playing {
    fn start(recorded: &Arc<Vec<f32>>, config: &EngineConfig, backend: &dyn Backend) -> Self {
        // Turned up beyond the usual, it plays as it was recorded.
        let gain = config.output_gain.min(1.0);
        let (at, recorded) = (Arc::new(AtomicUsize::new(0)), recorded.clone());
        let place = at.clone();
        let pull = move |out: &mut [f32]| {
            let from = place.fetch_add(out.len(), Ordering::Relaxed);
            let rest = recorded.get(from..).unwrap_or_default();
            out.iter_mut().zip(rest.iter().chain(std::iter::repeat(&0.0))).for_each(|(o, s)| *o = s * gain);
        };
        let (say, trouble) = mpsc::channel();
        Self { at, trouble, _output: backend.open_output(config.output.as_deref(), Box::new(pull), Box::new(move |why| _ = say.send(why))) }
    }
}

fn run(mut config: EngineConfig, backend: Box<dyn Backend>, controls: &Receiver<Control>, on_event: &OnTest) {
    let state = |s| on_event(TestEvent::State(s));
    let mut recording: Option<Recording> = None;
    let mut playing: Option<Playing> = None;
    let mut taken: Vec<f32> = Vec::new();
    let mut recorded = Arc::new(Vec::new());
    loop {
        // It has something to do only while it records or plays.
        let control = if recording.is_some() || playing.is_some() { controls.recv_timeout(Duration::from_millis(10)) } else { controls.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        let mut stop = false;
        match control {
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(Control::Tune(new)) => {
                config = *new;
                if let Some(r) = &mut recording {
                    r.mic.muted = config.muted;
                    r.mic.tune(&config, backend.as_ref());
                }
            }
            Ok(Control::Op(MicTestOp::Record)) if recording.is_none() => {
                playing = None;
                taken.clear();
                recorded = Default::default();
                recording = Some(Recording::start(&config, backend.as_ref()));
            }
            Ok(Control::Op(MicTestOp::StopRecording)) => stop = true,
            Ok(Control::Op(MicTestOp::Play)) if recording.is_none() && playing.is_none() && !recorded.is_empty() => {
                playing = Some(Playing::start(&recorded, &config, backend.as_ref()));
                state(MicTest::Playing);
            }
            Ok(Control::Op(MicTestOp::StopPlaying)) if playing.take().is_some() => state(MicTest::Recorded),
            Ok(Control::Op(MicTestOp::Cancel)) => {
                state(MicTest::Off);
                return;
            }
            Ok(Control::Op(_)) => {}
        }

        if let Some(r) = &mut recording {
            if r.mic.keys(Instant::now()) {
                on_event(TestEvent::Muted(r.mic.muted));
            }
            while let Some(frame) = r.input.next() {
                if !std::mem::replace(&mut r.began, true) {
                    state(MicTest::Recording);
                }
                let heard = r.mic.frame(&frame, Instant::now());
                taken.extend_from_slice(&heard);
                r.level.frame(&heard).into_iter().for_each(|l| on_event(TestEvent::Level(l)));
            }
            let trouble = r.input.trouble();
            stop |= trouble.is_some();
            trouble.into_iter().for_each(|why| on_event(TestEvent::Failed(why)));
            if stop || taken.len() + FRAME > LONGEST {
                recording = None;
                taken.truncate(LONGEST);
                recorded = Arc::new(std::mem::take(&mut taken));
                state(if recorded.is_empty() { MicTest::Off } else { MicTest::Recorded });
            }
        }
        if let Some(p) = &playing {
            let trouble = p.trouble.try_iter().last();
            if trouble.is_some() || p.at.load(Ordering::Relaxed) >= recorded.len() + 3 * FRAME {
                trouble.into_iter().for_each(|why| on_event(TestEvent::Failed(why)));
                playing = None;
                state(MicTest::Recorded);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ptt::window_key;
    use crate::testing::{FakeSound, pitch};
    use model::voice::{TalkMode, Threshold};

    fn start(sound: &FakeSound, config: EngineConfig) -> (MicTester, Receiver<TestEvent>) {
        let (tx, events) = mpsc::channel();
        (MicTester::start(config, Box::new(sound.clone()), Box::new(move |e| _ = tx.send(e))), events)
    }

    /// The next event that isn't a level, and the highest level until then.
    fn next(events: &Receiver<TestEvent>) -> (TestEvent, f32) {
        let mut most = 0f32;
        loop {
            match events.recv_timeout(Duration::from_secs(8)).unwrap() {
                TestEvent::Level(l) => most = most.max(l),
                e => return (e, most),
            }
        }
    }

    #[test]
    fn it_records_and_plays_what_others_would_hear() {
        let sound = FakeSound::new(440.0);
        let (test, events) = start(&sound, EngineConfig { input_gain: 0.5, output_gain: 4.0, output: Some("headset".into()), ..Default::default() });
        test.op(MicTestOp::Play);
        test.op(MicTestOp::Record);
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Recording), "there was nothing to play");
        std::thread::sleep(Duration::from_millis(700));
        test.op(MicTestOp::StopRecording);
        let (e, level) = next(&events);
        assert_eq!(e, TestEvent::State(MicTest::Recorded));
        // Half of a tone of 0.3, whose mean is 0.7 of the peak, and 1.2 of that.
        assert!((level - 0.127).abs() < 0.01, "level {level}");
        assert!(sound.heard().is_empty(), "nothing plays while it records");

        test.op(MicTestOp::Play);
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Playing));
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Recorded), "it ends by itself");
        let heard = sound.heard();
        let middle = &heard[FRAME * 10..FRAME * 20];
        assert!((pitch(middle) - 440.0).abs() < 12.0);
        let peak = middle.iter().fold(0f32, |a, s| a.max(*s));
        assert!((peak - 0.15).abs() < 0.01, "as recorded, not four times as loud: {peak}");
        assert_eq!(sound.output().as_deref(), Some("headset"));

        test.op(MicTestOp::Play);
        next(&events);
        test.op(MicTestOp::Record);
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Recording), "a new one while the old one plays");
        test.op(MicTestOp::Cancel);
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Off));
    }

    #[test]
    fn the_key_and_a_missing_microphone() {
        let sound = FakeSound::new(440.0);
        let config = EngineConfig { mode: TalkMode::Open, key: Some("F22".into()), threshold: Threshold::Off, ..Default::default() };
        let (test, events) = start(&sound, config.clone());
        test.op(MicTestOp::Record);
        next(&events);
        window_key("F22", true);
        assert_eq!(next(&events).0, TestEvent::Muted(true));
        std::thread::sleep(Duration::from_millis(300));
        test.op(MicTestOp::StopRecording);
        next(&events);
        assert!(sound.heard().iter().any(|s| s.abs() > 0.01), "the key makes its sound");

        let (test, events) = start(&FakeSound::default(), config);
        test.op(MicTestOp::Record);
        assert_eq!(next(&events).0, TestEvent::Failed("no microphone".into()));
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Off));
    }

    #[test]
    fn it_ends_when_the_devices_go() {
        let sound = FakeSound::new(440.0);
        let (test, events) = start(&sound, EngineConfig::default());
        test.op(MicTestOp::Record);
        next(&events);
        std::thread::sleep(Duration::from_millis(300));
        sound.remove_microphone(None);
        assert_eq!(next(&events).0, TestEvent::Failed("The microphone stopped.".into()));
        assert_eq!(next(&events).0, TestEvent::State(MicTest::Recorded), "what came before is kept");
        sound.plug_speakers(false);
        test.op(MicTestOp::Play);
        assert_eq!([next(&events).0, next(&events).0, next(&events).0], [TestEvent::State(MicTest::Playing), TestEvent::Failed("no speakers".into()), TestEvent::State(MicTest::Recorded)]);
    }
}
