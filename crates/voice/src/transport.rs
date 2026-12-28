//! The audio connection to a voice server, as the engine needs it.

use crate::sdp::Description;
use std::time::Duration;

/// What happened on the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportEvent {
    /// Reachable and encrypted.
    Connected,
    /// Someone's audio. `seq` doesn't wrap around.
    Audio { ssrc: u32, seq: u64, payload: Vec<u8> },
    /// The server stopped answering (it may come back).
    Lost,
    /// It's answering again.
    Back,
}

/// One connection to a voice server. An error means that it's gone for good.
pub trait Transport: Send {
    /// The stream number our own audio goes out on.
    fn ssrc(&self) -> u32;

    /// The offer for `WebRTCClient.InitiateWebRTCConnection`, as JSON.
    fn offer(&mut self) -> String;

    /// Take the server's answer and begin to connect.
    fn apply_answer(&mut self, answer: &Description) -> Result<(), String>;

    /// The people we should expect audio from, replacing the last list. Before
    /// that it is the one of the answer. Packets of any other stream are to be
    /// dropped here, before they cost anything; the mixer ignores them too.
    fn expect_speakers(&mut self, ssrcs: &[u32]);

    /// Queue one Opus packet to send.
    fn send_audio(&mut self, seq: u64, time: u32, payload: &[u8]);

    /// Do one round of network work, waiting at most `max_wait` for a packet.
    fn step(&mut self, max_wait: Duration, events: &mut Vec<TransportEvent>) -> Result<(), String>;

    /// Why a connection that never came up failed.
    fn how_far(&self) -> String {
        "the voice server never replied".into()
    }
}
