//! Voice chat: who's in a call, what you've muted, and your audio settings.

use crate::SteamId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Who or what a call is with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallTarget {
    Friend(SteamId),
    Room { group: u64, room: u64 },
}

/// How far along a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallPhase {
    /// Setting up the audio connection.
    #[default]
    Connecting,
    /// Waiting for the friend to pick up.
    Ringing,
    InCall,
}

/// Someone in a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Participant {
    pub steam_id: SteamId,
    /// How loud they talk at this moment, up to 100. 0: they do not.
    pub loud: u8,
    /// They muted their microphone.
    pub muted: bool,
    /// They turned their sound off.
    pub deaf: bool,
    /// They joined without a microphone.
    pub no_mic: bool,
}

/// The call you're in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub target: CallTarget,
    pub phase: CallPhase,
    /// Everyone in it, you included.
    pub people: Vec<Participant>,
    pub muted: bool,
    pub deaf: bool,
    /// Why you can't be heard, if the microphone didn't open.
    pub mic_problem: Option<String>,
    /// Why you can't hear, if the speakers didn't open.
    pub speaker_problem: Option<String>,
    /// You began it. Otherwise you picked up.
    pub mine: bool,
    /// Somebody has picked up, or you were in the call or the channel.
    pub agreed: bool,
    /// The audio connection failed and is being made again.
    pub again: bool,
    /// The friend was in it and has left. They can come back.
    pub left: bool,
}

/// What the chat with a friend tells of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallLine {
    /// The friend calls and waits.
    Calls,
    /// I have called them and wait.
    Called,
    /// This person hung up or did not want it.
    EndedBy(SteamId),
    Ended,
}

/// Calls and who's ringing you.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceState {
    pub call: Option<Call>,
    /// Friends calling you right now.
    pub incoming: Vec<SteamId>,
}

/// A microphone or speaker to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
}

/// Why a call ended, when it's worth telling you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// You hung up, or everyone left.
    Finished,
    Declined,
    NoAnswer,
    /// You were alone in it for an hour and said nothing.
    Idle,
    Failed(String),
}

/// When the microphone is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TalkMode {
    /// Always. The key mutes it and opens it again.
    #[default]
    Open,
    /// While the key is held.
    PushToTalk,
    /// While the key is not held.
    PushToMute,
}

/// What is quieter than this isn't sent. Steam's settings no longer offer
/// `Low`, and show it as `Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Threshold {
    Off,
    Low,
    #[default]
    Medium,
    High,
}

/// The key or mouse button for the microphone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TalkKey {
    /// Its place on the keyboard, by the name of the key there on an American
    /// one (see `voice::ptt::KEYS`).
    pub name: String,
    /// What is printed on it.
    pub label: String,
}

/// The loudest a microphone or the speakers go, and one person.
pub const MOST_VOLUME: f32 = 4.0;
pub const MOST_VOLUME_OF_ONE: f32 = 2.0;

/// Your voice chat settings. Saved on this computer, like Steam's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// `None` follows the system's default.
    pub input: Option<String>,
    pub output: Option<String>,
    /// 1.0 is normal; up to [`MOST_VOLUME`].
    pub input_volume: f32,
    pub output_volume: f32,
    pub mode: TalkMode,
    pub key: Option<TalkKey>,
    /// A short sound when the key opens or closes the microphone.
    pub toggle_sound: bool,
    pub threshold: Threshold,
    /// Volume per person, when it isn't the normal 1.0.
    pub people: HashMap<SteamId, f32>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            input_volume: 1.0,
            output_volume: 1.0,
            mode: TalkMode::default(),
            key: None,
            toggle_sound: true,
            threshold: Threshold::default(),
            people: HashMap::new(),
        }
    }
}

impl VoiceSettings {
    pub fn volume_of(&self, who: SteamId) -> f32 {
        self.people.get(&who).copied().unwrap_or(1.0)
    }

    /// Set someone's volume (0 to 2); the normal 1.0 isn't kept.
    pub fn set_volume(&mut self, who: SteamId, volume: f32) {
        let v = volume.clamp(0.0, MOST_VOLUME_OF_ONE);
        if (v - 1.0).abs() < 0.005 {
            self.people.remove(&who);
        } else {
            self.people.insert(who, v);
        }
    }
}

/// How far the microphone test is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MicTest {
    #[default]
    Off,
    Recording,
    /// There is something to listen to.
    Recorded,
    Playing,
}

/// A step of the microphone test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicTestOp {
    Record,
    StopRecording,
    Play,
    StopPlaying,
    /// Forget the recording.
    Cancel,
}

/// Something to do with voice chat.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceOp {
    CallFriend(SteamId),
    JoinRoom { group: u64, room: u64 },
    /// Make a voice channel without a name and join it. Steam removes it when
    /// it is empty.
    NewRoom { group: u64 },
    /// Pick up a friend's call.
    Accept(SteamId),
    Decline(SteamId),
    /// Hang up, or leave the channel.
    Leave,
    SetMuted(bool),
    SetDeaf(bool),
    SetPersonVolume(SteamId, f32),
    /// Calls of friends don't reach you.
    DoNotDisturb(bool),
    SetSettings(VoiceSettings),
    /// List microphones and speakers (answers with [`VoiceEvent::Devices`]).
    ListDevices,
    MicTest(MicTestOp),
}

/// What voice chat tells the app.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceEvent {
    /// Whether calls can be made and taken. Comes once, before all others.
    Ready(bool),
    State(VoiceState),
    Ended(CallEnd),
    /// For the chat with `friend`, at this Unix time.
    Line { friend: SteamId, line: CallLine, time: u64 },
    Settings(VoiceSettings),
    Devices { inputs: Vec<AudioDevice>, outputs: Vec<AudioDevice> },
    /// `level` is how loud the microphone is while it records, from 0. Speech
    /// is about 0.1.
    MicTest { state: MicTest, level: f32 },
    /// Something didn't work that has no call to end.
    Problem(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_normal_volume_isnt_stored() {
        let mut s = VoiceSettings::default();
        s.set_volume(7, 1.5);
        assert_eq!(s.volume_of(7), 1.5);
        s.set_volume(7, 1.0);
        assert!(s.people.is_empty());
        assert_eq!(s.volume_of(7), 1.0);
    }

    #[test]
    fn volume_stays_in_range() {
        let mut s = VoiceSettings::default();
        s.set_volume(1, 9.0);
        s.set_volume(2, -1.0);
        assert_eq!((s.volume_of(1), s.volume_of(2)), (2.0, 0.0));
    }

    #[test]
    fn old_saved_settings_still_load() {
        let s: VoiceSettings = serde_json::from_str(r#"{"mode":"PushToTalk"}"#).unwrap();
        assert_eq!(s, VoiceSettings { mode: TalkMode::PushToTalk, ..Default::default() });
        assert_eq!(s.threshold, Threshold::Medium, "as in Steam");
    }
}
