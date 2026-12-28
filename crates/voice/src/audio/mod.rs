//! Microphones and speakers. Everything here is 48 kHz, one channel, in
//! 20 ms frames; the system converts to and from what the device uses.

use crate::ptt::KeyState;
use model::voice::AudioDevice;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(target_os = "linux"))]
#[path = "none.rs"]
mod platform;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

/// List what's plugged in.
pub fn devices() -> Devices {
    platform::devices().unwrap_or_else(|e| {
        tracing::warn!("voice: can't list audio devices: {e}");
        Devices::default()
    })
}

/// Gets each 20 ms from the microphone.
pub type OnFrame = Box<dyn FnMut(&[f32]) + Send>;
/// Fills the next 20 ms for the speakers.
pub type Pull = Box<dyn FnMut(&mut [f32]) + Send>;
/// Is told why there is no sound, maybe more than once. The stream goes on
/// trying, so sound that comes after it means that the trouble is over.
pub type OnTrouble = Box<dyn FnMut(String) + Send>;

/// Something playing or recording; dropping it stops it.
pub trait Stream: Send {}

/// Where audio comes from and goes to, and who sees the key to talk (tests use
/// a stand-in).
pub trait Backend: Send {
    /// Returns at once, like [`Backend::open_output`]: a device or a sound
    /// server can take long to answer.
    fn open_input(&self, device: Option<&str>, on_frame: OnFrame, on_trouble: OnTrouble) -> Box<dyn Stream>;
    fn open_output(&self, device: Option<&str>, pull: Pull, on_trouble: OnTrouble) -> Box<dyn Stream>;

    /// Tell `state` about a key while other programs are in front. Those of
    /// Aurora's own windows come from [`crate::ptt::window_key`].
    fn follow_key(&self, _name: &str, _state: KeyState) -> Option<Box<dyn Stream>> {
        None
    }
}

/// The real devices.
pub struct System;

impl Backend for System {
    fn open_input(&self, device: Option<&str>, on_frame: OnFrame, on_trouble: OnTrouble) -> Box<dyn Stream> {
        platform::open_input(device, on_frame, on_trouble)
    }

    fn open_output(&self, device: Option<&str>, pull: Pull, on_trouble: OnTrouble) -> Box<dyn Stream> {
        platform::open_output(device, pull, on_trouble)
    }

    fn follow_key(&self, name: &str, state: KeyState) -> Option<Box<dyn Stream>> {
        crate::ptt::follow_elsewhere(name, state)
    }
}
