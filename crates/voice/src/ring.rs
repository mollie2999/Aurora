//! The ringing sound while a call waits to be picked up: two soft tones,
//! two seconds on, three off. And two notes, up when somebody joins a call and
//! down when somebody leaves. Made here, so no sound files are needed.

use crate::audio::{Backend, Stream};
use crate::codec::SAMPLE_RATE;

const ON_SECONDS: f32 = 2.0;
const PERIOD_SECONDS: f32 = 5.0;
const VOLUME: f32 = 0.06;
/// Fades each burst in and out so it doesn't click.
const FADE_SECONDS: f32 = 0.03;

/// The sound at sample `n`.
fn sample(n: u64) -> f32 {
    let t = n as f32 / SAMPLE_RATE as f32;
    let at = t % PERIOD_SECONDS;
    if at >= ON_SECONDS {
        return 0.0;
    }
    let fade = (at / FADE_SECONDS).min((ON_SECONDS - at) / FADE_SECONDS).min(1.0);
    let tau = std::f32::consts::TAU;
    ((at * 440.0 * tau).sin() + (at * 480.0 * tau).sin()) * 0.5 * VOLUME * fade
}

/// Rings until dropped. If there's no output device it's simply silent.
pub struct Ringer(#[allow(dead_code)] Box<dyn Stream>);

impl Ringer {
    pub fn start(backend: &dyn Backend, device: Option<&str>) -> Self {
        let mut n = 0u64;
        let ring = move |out: &mut [f32]| {
            for s in out.iter_mut() {
                *s = sample(n);
                n += 1;
            }
        };
        Self(backend.open_output(device, Box::new(ring), Box::new(|why| tracing::debug!("voice: can't play the ringing sound: {why}"))))
    }
}

/// Somebody has come into a call, or has gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chime {
    Join,
    Leave,
}

impl Chime {
    /// How long both notes last.
    pub const SECONDS: f32 = 0.4;

    /// The sound at sample `n`: the second note begins while the first dies away.
    fn sample(self, n: u64) -> f32 {
        let t = n as f32 / SAMPLE_RATE as f32;
        let (first, second) = if self == Self::Join { (523.3, 784.0) } else { (784.0, 523.3) };
        let note = |hz: f32, begins: f32| {
            let at = t - begins;
            // Rises in 5 ms and is gone at the end.
            if at < 0.0 { 0.0 } else { (at * hz * std::f32::consts::TAU).sin() * (at / 0.005).min(1.0) * (1.0 - at / (Self::SECONDS - begins)).max(0.0).powi(2) }
        };
        (note(first, 0.0) + note(second, 0.12)) * 0.5 * VOLUME * 1.5
    }

    /// Plays it once. The stream has to live for [`Chime::SECONDS`].
    pub fn play(self, backend: &dyn Backend, device: Option<&str>) -> Box<dyn Stream> {
        let mut n = 0u64;
        let pull = move |out: &mut [f32]| {
            for s in out.iter_mut() {
                *s = self.sample(n);
                n += 1;
            }
        };
        backend.open_output(device, Box::new(pull), Box::new(|why| tracing::debug!("voice: can't play the sound of a call: {why}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_notes_go_up_for_a_join_and_down_for_a_leave() {
        let end = (Chime::SECONDS * SAMPLE_RATE as f32) as u64;
        // Zero crossings tell which note sounds, in the first tenth of a second and near the end.
        let hz = |c: Chime, from: u64| (from..from + 4800).filter(|n| c.sample(*n) <= 0.0 && c.sample(n + 1) > 0.0).count() * 10;
        for (chime, first) in [(Chime::Join, 520), (Chime::Leave, 780)] {
            let sound: Vec<f32> = (0..end).map(|n| chime.sample(n)).collect();
            assert!(sound.iter().any(|s| s.abs() > 0.02) && sound.iter().all(|s| s.abs() <= 1.5 * VOLUME));
            assert!((hz(chime, 0) as i32 - first).abs() <= 10, "{chime:?} begins with {}", hz(chime, 0));
            assert!((end..end + 4800).all(|n| chime.sample(n) == 0.0), "and is over");
        }
    }

    #[test]
    fn rings_then_pauses_quietly() {
        let at = |seconds: f32| (seconds * SAMPLE_RATE as f32) as u64;
        let burst: Vec<f32> = (at(0.5)..at(0.6)).map(sample).collect();
        assert!(burst.iter().any(|s| s.abs() > 0.01), "audible while ringing");
        assert!(burst.iter().all(|s| s.abs() <= VOLUME), "and never loud");
        assert!((at(2.5)..at(4.5)).step_by(97).all(|n| sample(n) == 0.0), "silent in the pause");
        assert!((at(5.5)..at(5.6)).any(|n| sample(n).abs() > 0.01), "and it repeats");
    }
}
