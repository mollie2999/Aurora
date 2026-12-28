//! Steam voice chat.
//!
//! Nobody connects to anybody else directly: every person, on any client,
//! has one encrypted audio connection to a Valve voice server, and that
//! server passes the audio around.
//!
//! - [`sdp`]: the text the two sides swap to set the connection up (through
//!   the normal Steam connection).
//! - [`transport`]: what the rest needs of that connection. There is no real
//!   one yet, only one in memory, for tests.
//! - [`codec`]: Opus, the voice format Steam uses.
//! - [`mix`]: evens out each person's packets and mixes them together.
//! - [`audio`]: microphones and speakers.
//! - [`mic_test`]: records the microphone and plays it back.
//! - [`engine`]: runs all of it during a call.
//! - [`ptt`]: the key to talk or to mute.
//! - [`ring`]: the sound while a call waits to be picked up.

pub mod audio;
pub mod codec;
pub mod engine;
mod mic;
pub mod mic_test;
pub mod mix;
pub mod ptt;
pub mod ring;
pub mod sdp;
#[doc(hidden)]
pub mod testing;
pub mod transport;

pub use engine::{Engine, EngineConfig, EngineEvent};
pub use mic_test::{MicTester, TestEvent};
pub use sdp::Description;
pub use transport::{Transport, TransportEvent};
