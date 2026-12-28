//! Voice chat in the demo: it acts out calls and the microphone test, without
//! a network, a microphone or a sound. A friend who is away refuses a call, the
//! others pick up. Who is asked "call me" in a chat does so.

use client::Event;
use model::voice::{AudioDevice, Call, CallEnd, CallLine, CallPhase, CallTarget, MicTest, MicTestOp, Participant, VoiceEvent, VoiceOp, VoiceSettings, VoiceState};
use model::{ChatRoomChannel, SteamId, account_to_steam_id, steam_id_to_account};
use std::time::Duration;

/// What happens later.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Calls(SteamId),
    /// Nobody picked up, and they hang up.
    GivesUp(SteamId),
    Rings,
    Answers(SteamId, bool),
    /// The audio connection is there.
    Connected,
    Comes(SteamId),
    /// Another person has the word.
    Talks(usize),
}

pub struct Voice {
    me: SteamId,
    group: u64,
    /// The channels of the group, with who is in them.
    rooms: Vec<ChatRoomChannel>,
    state: VoiceState,
    settings: VoiceSettings,
    muted: bool,
    deaf: bool,
    /// By time since the start of the demo.
    steps: Vec<(Duration, Step)>,
}

fn seconds(s: f32) -> Duration {
    Duration::from_secs_f32(s)
}

fn voice(e: VoiceEvent) -> Event {
    Event::Voice(e)
}

impl Voice {
    pub fn new(me: SteamId, group: u64, rooms: Vec<ChatRoomChannel>) -> Self {
        Self { me, group, rooms, state: Default::default(), settings: Default::default(), muted: false, deaf: false, steps: Vec::new() }
    }

    /// When something happens by itself.
    pub fn next(&self) -> Option<Duration> {
        self.steps.iter().map(|s| s.0).min()
    }

    fn later(&mut self, at: Duration, step: Step) {
        self.steps.push((at, step));
    }

    /// Somebody was asked to call.
    pub fn asked(&mut self, friend: SteamId, now: Duration) {
        self.later(now + seconds(2.0), Step::Calls(friend));
    }

    fn line(friend: SteamId, line: CallLine) -> Event {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        voice(VoiceEvent::Line { friend, line, time })
    }

    fn shown(&self) -> Event {
        voice(VoiceEvent::State(self.state.clone()))
    }

    fn room(&mut self, id: u64) -> Option<&mut ChatRoomChannel> {
        self.rooms.iter_mut().find(|r| r.id == id)
    }

    /// Goes into the channel of the call or out of it.
    fn rooms_changed(&mut self, room: u64, there: bool) -> Event {
        let me = steam_id_to_account(self.me);
        if let Some(room) = self.room(room) {
            room.members_in_voice.retain(|m| *m != me);
            if there {
                room.members_in_voice.push(me);
            }
        }
        // Steam removes a channel without a name when nobody is in it.
        self.rooms.retain(|r| !r.voice_allowed || !r.name.is_empty() || !r.members_in_voice.is_empty());
        Event::GroupRoomsChanged { group_id: self.group, default_chat_id: 0, rooms: self.rooms.clone() }
    }

    /// Ends the call, if there is one.
    fn end(&mut self, why: CallEnd) -> Vec<Event> {
        let Some(call) = self.state.call.take() else { return Vec::new() };
        self.steps.retain(|(_, s)| matches!(s, Step::Calls(_) | Step::GivesUp(_)));
        let place = match call.target {
            CallTarget::Friend(f) => Self::line(f, CallLine::EndedBy(if why == CallEnd::Declined { f } else { self.me })),
            CallTarget::Room { room, .. } => self.rooms_changed(room, false),
        };
        vec![place, voice(VoiceEvent::Ended(why))]
    }

    fn begin(&mut self, target: CallTarget, mine: bool, now: Duration) -> Vec<Event> {
        let out = self.end(CallEnd::Finished);
        self.state.call = Some(Call { target, phase: CallPhase::Connecting, people: Vec::new(), muted: self.muted, deaf: self.deaf, mic_problem: None, speaker_problem: None, mine, agreed: !mine, again: false, left: false });
        let ring = mine && matches!(target, CallTarget::Friend(_));
        self.later(now + seconds(1.0), if ring { Step::Rings } else { Step::Connected });
        out
    }

    /// `refuses`: the friend who is called does not want to.
    pub fn answer(&mut self, op: VoiceOp, now: Duration, refuses: bool) -> Vec<Event> {
        let mut out = Vec::new();
        match op {
            VoiceOp::CallFriend(f) | VoiceOp::Accept(f) if self.state.incoming.contains(&f) => {
                self.state.incoming.retain(|x| *x != f);
                self.steps.retain(|(_, s)| *s != Step::GivesUp(f));
                out = self.begin(CallTarget::Friend(f), false, now);
            }
            VoiceOp::CallFriend(f) => {
                out = self.begin(CallTarget::Friend(f), true, now);
                self.later(now + seconds(5.0), Step::Answers(f, !refuses));
            }
            VoiceOp::Accept(_) | VoiceOp::DoNotDisturb(_) => {}
            VoiceOp::JoinRoom { group, room } => out = self.begin(CallTarget::Room { group, room }, true, now),
            VoiceOp::NewRoom { group } => {
                let id = self.rooms.iter().map(|r| r.id).max().unwrap_or(0) + 1;
                out = self.begin(CallTarget::Room { group, room: id }, true, now);
                self.rooms.push(ChatRoomChannel { id, voice_allowed: true, sort_order: id as u32, ..Default::default() });
                out.push(self.rooms_changed(id, true));
            }
            VoiceOp::Decline(f) => {
                self.steps.retain(|(_, s)| *s != Step::GivesUp(f));
                self.state.incoming.retain(|x| *x != f);
                out.push(Self::line(f, CallLine::EndedBy(self.me)));
            }
            VoiceOp::Leave => out = self.end(CallEnd::Finished),
            VoiceOp::SetMuted(on) => self.muted = on,
            VoiceOp::SetDeaf(on) => self.deaf = on,
            VoiceOp::SetPersonVolume(who, volume) => {
                self.settings.set_volume(who, volume);
                out.push(voice(VoiceEvent::Settings(self.settings.clone())));
            }
            VoiceOp::SetSettings(s) => {
                self.settings = s;
                out.push(voice(VoiceEvent::Settings(self.settings.clone())));
            }
            VoiceOp::ListDevices => {
                let d = |id: &str, name: &str| AudioDevice { id: id.into(), name: name.into() };
                out.push(voice(VoiceEvent::Devices { inputs: vec![d("mic1", "Headset Microphone"), d("mic2", "Webcam Microphone")], outputs: vec![d("out1", "Headphones"), d("out2", "Speakers")] }));
            }
            VoiceOp::MicTest(op) => {
                let (state, level) = match op {
                    MicTestOp::Record => (MicTest::Recording, 0.21),
                    MicTestOp::StopRecording | MicTestOp::StopPlaying => (MicTest::Recorded, 0.0),
                    MicTestOp::Play => (MicTest::Playing, 0.0),
                    MicTestOp::Cancel => (MicTest::Off, 0.0),
                };
                out.push(voice(VoiceEvent::MicTest { state, level }));
            }
        }
        if let Some(c) = &mut self.state.call {
            (c.muted, c.deaf) = (self.muted, self.deaf);
        }
        out.push(self.shown());
        out
    }

    /// What has happened by now.
    pub fn tick(&mut self, now: Duration) -> Vec<Event> {
        let mut out = Vec::new();
        self.steps.sort_by_key(|s| s.0);
        while let Some((at, step)) = self.steps.first().copied().filter(|s| s.0 <= now) {
            self.steps.remove(0);
            out.extend(self.step(at, step));
        }
        if !out.is_empty() {
            out.push(self.shown());
        }
        out
    }

    fn step(&mut self, at: Duration, step: Step) -> Vec<Event> {
        match step {
            Step::Calls(f) if !self.state.incoming.contains(&f) => {
                self.state.incoming.push(f);
                self.later(at + seconds(60.0), Step::GivesUp(f));
                return vec![Self::line(f, CallLine::Calls)];
            }
            Step::GivesUp(f) if self.state.incoming.contains(&f) => {
                self.state.incoming.retain(|x| *x != f);
                return vec![Self::line(f, CallLine::EndedBy(f))];
            }
            Step::Calls(_) | Step::GivesUp(_) => return Vec::new(),
            Step::Answers(_, false) => return self.end(CallEnd::Declined),
            _ => {}
        }
        let me = self.me;
        let Some(call) = &mut self.state.call else { return Vec::new() };
        let person = |steam_id| Participant { steam_id, ..Default::default() };
        let mut out = Vec::new();
        match step {
            Step::Rings => {
                call.phase = CallPhase::Ringing;
                if let CallTarget::Friend(f) = call.target {
                    out.push(Self::line(f, CallLine::Called));
                }
            }
            Step::Answers(..) => {
                (call.phase, call.agreed) = (CallPhase::Connecting, true);
                self.later(at + seconds(0.5), Step::Connected);
            }
            Step::Connected => {
                (call.phase, call.agreed) = (CallPhase::InCall, true);
                call.people = vec![person(me)];
                match call.target {
                    CallTarget::Friend(f) => self.later(at + seconds(1.0), Step::Comes(f)),
                    CallTarget::Room { room, .. } => {
                        let there = self.room(room).map(|r| r.members_in_voice.clone()).unwrap_or_default();
                        // The second of them is muted.
                        let others = there.into_iter().map(account_to_steam_id).filter(|p| *p != me).enumerate().map(|(i, p)| Participant { muted: i == 1, ..person(p) });
                        self.state.call.iter_mut().for_each(|c| c.people.extend(others.clone()));
                        out.push(self.rooms_changed(room, true));
                        self.later(at + seconds(1.0), Step::Talks(0));
                    }
                }
            }
            Step::Comes(f) => {
                call.people.push(person(f));
                self.later(at + seconds(1.0), Step::Talks(0));
            }
            Step::Talks(turn) => {
                // One after the other, me too, unless they are muted.
                let n = call.people.len().max(1);
                let muted = call.muted;
                for (i, p) in call.people.iter_mut().enumerate() {
                    let talks = i == (turn + 1) % n && !p.muted && !(p.steam_id == me && muted);
                    p.loud = if talks { 70 } else { 0 };
                }
                self.later(at + seconds(2.0), Step::Talks(turn + 1));
            }
            _ => {}
        }
        // Also where nothing else is told, the state has changed.
        out.insert(0, self.shown());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: SteamId = account_to_steam_id(1);
    const FRIEND: SteamId = account_to_steam_id(2);

    struct Demo {
        voice: Voice,
        now: Duration,
        lines: Vec<CallLine>,
    }

    impl Demo {
        fn new() -> Self {
            let room = ChatRoomChannel { id: 3, name: "Lobby".into(), voice_allowed: true, members_in_voice: vec![2, 3, 4], ..Default::default() };
            Self { voice: Voice::new(ME, 7, vec![room]), now: Duration::ZERO, lines: Vec::new() }
        }

        fn hear(&mut self, events: Vec<Event>) {
            self.lines.extend(events.iter().filter_map(|e| if let Event::Voice(VoiceEvent::Line { line, .. }) = e { Some(*line) } else { None }));
        }

        fn say(&mut self, op: VoiceOp, refuses: bool) {
            let events = self.voice.answer(op, self.now, refuses);
            self.hear(events);
        }

        fn wait(&mut self, time: f32) -> Option<(CallPhase, usize)> {
            self.now += seconds(time);
            let events = self.voice.tick(self.now);
            self.hear(events);
            self.voice.state.call.as_ref().map(|c| (c.phase, c.people.len()))
        }
    }

    #[test]
    fn the_demo_acts_out_calls() {
        let mut d = Demo::new();
        d.say(VoiceOp::CallFriend(FRIEND), false);
        assert_eq!(d.wait(2.0), Some((CallPhase::Ringing, 0)));
        assert_eq!(d.wait(4.0), Some((CallPhase::InCall, 1)));
        assert_eq!(d.wait(2.0), Some((CallPhase::InCall, 2)));
        assert!(d.voice.state.call.as_ref().unwrap().people[1].loud > 0);
        d.say(VoiceOp::SetMuted(true), false);
        d.say(VoiceOp::Leave, false);
        assert_eq!((d.wait(0.0), d.lines.as_slice()), (None, &[CallLine::Called, CallLine::EndedBy(ME)][..]));

        d.say(VoiceOp::CallFriend(FRIEND), true);
        assert!(d.voice.state.call.as_ref().unwrap().muted, "it stays so in the next call");
        assert_eq!(d.wait(6.0), None);
        assert_eq!(d.lines.pop(), Some(CallLine::EndedBy(FRIEND)));

        d.voice.asked(FRIEND, d.now);
        d.wait(3.0);
        assert_eq!((d.voice.state.incoming.as_slice(), d.lines.pop()), (&[FRIEND][..], Some(CallLine::Calls)));
        d.say(VoiceOp::Accept(FRIEND), false);
        assert_eq!(d.wait(3.0), Some((CallPhase::InCall, 2)));
        assert!(!d.voice.state.call.as_ref().unwrap().mine && d.voice.state.incoming.is_empty());
    }

    #[test]
    fn the_channel_of_the_demo_has_four_people() {
        let mut d = Demo::new();
        d.say(VoiceOp::JoinRoom { group: 7, room: 3 }, false);
        assert_eq!(d.wait(1.5), Some((CallPhase::InCall, 4)));
        assert_eq!(d.voice.rooms[0].members_in_voice, [2, 3, 4, 1]);
        d.say(VoiceOp::NewRoom { group: 7 }, false);
        assert_eq!((d.wait(1.5), d.voice.rooms.len()), (Some((CallPhase::InCall, 1)), 2));
        d.say(VoiceOp::Leave, false);
        assert_eq!((d.voice.rooms.len(), d.voice.rooms[0].members_in_voice.len()), (1, 3), "an empty channel without a name is gone");
        assert_eq!(d.voice.next(), None, "nothing happens any more");
    }
}
