//! The steps of a call, the same ones Steam's own client takes, with no
//! network or audio in here: it takes what happened and says what to do.
//!
//! 1. Get the audio connection up (`Connect`, `StartEngine`) and wait until
//!    both our side and Steam say it works.
//! 2. Join: a channel directly; a friend by ringing them, or by having
//!    answered their call first.
//! 3. Tell Steam which audio connection belongs to the call (`Report`). Only
//!    then does the microphone start going out.
//!
//! When the audio connection fails it starts over at 1 after a while, again and
//! again, as Steam does. What Steam refuses ends the call.

use model::voice::{Call, CallEnd, CallLine, CallPhase, CallTarget, Participant, VoiceOp, VoiceSettings, VoiceState};
use model::{SteamId, account_to_steam_id as person, steam_id_to_account as account};
use std::collections::BTreeMap;
use std::time::Duration;
use voice::engine::{EngineEvent, ME, Roster};
use voice::ring::Chime;

/// Where the audio connection runs (Steam wants this back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Session {
    pub ssrc: u32,
    pub client_ip: u32,
    pub client_port: u32,
    pub server_ip: u32,
    pub server_port: u32,
}

/// A voice notification from Steam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    SessionConnected(Session),
    /// Who's on which audio stream changed.
    Remote { kind: String, version: u64, streams: Vec<(u32, u32)> },
    CallRequested { voice_chat: u64, from: SteamId },
    CallResponse { voice_chat: u64, from: SteamId, accepted: bool },
    UserJoined { voice_chat: u64, user: SteamId },
    UserLeft { voice_chat: u64, user: SteamId },
    Status { voice_chat: u64, user: SteamId, muted: bool, deaf: bool, no_mic: bool },
    Ended { voice_chat: u64 },
    Rejoin { group: u64, room: u64 },
}

/// Why Steam gave no answer that helps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub why: String,
    /// It never arrived, or failed for no given reason: another time it may work.
    pub maybe_later: bool,
}

/// The answer to something we asked Steam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The server's answer to our offer.
    Offer(Result<String, Refusal>),
    /// We told Steam we picked up.
    Answered(Result<(), Refusal>),
    Joined(Result<u64, Refusal>),
    Requested(Result<u64, Refusal>),
    Reported(Result<(), Refusal>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Op(VoiceOp),
    Notice(Notice),
    Engine(EngineEvent),
    Reply(Reply),
    /// It can't work, now or later: no codec, or an answer nobody can read.
    Broken(String),
    /// The wait after a failure is over.
    Retry,
    /// Steam has not confirmed the audio connection for a minute.
    ConnectTimeout,
    /// Nobody picked up in time.
    RingTimeout,
    /// Nobody else was in the call for a long time, and nothing was said.
    Idle,
    /// The Steam connection dropped.
    Disconnected,
}

/// What to do next.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Make an offer and send it to Steam.
    Connect,
    StartEngine { answer: String },
    StopEngine,
    JoinRoom { group: u64, room: u64 },
    LeaveRoom { group: u64, room: u64 },
    RequestCall(SteamId),
    AnswerCall { friend: SteamId, voice_chat: u64, accept: bool },
    EndCall(SteamId),
    Report { voice_chat: u64, session: Session },
    SendStatus { voice_chat: u64, muted: bool, deaf: bool, no_mic: bool },
    Acknowledge { version: u64, session: Session },
    Transmit(bool),
    Mute(bool),
    Deaf(bool),
    Speakers(Vec<u32>),
    PersonGain(u32, f32),
    /// The settings changed: devices, volumes, the key and the threshold.
    Tune,
    /// Send [`Input::Retry`] after this time.
    RetryIn(Duration),
    Ring(bool),
    /// Start the timer for nobody picking up.
    RingTimer,
    SaveSettings,
    Ended(CallEnd),
}

/// What a person hears or reads of a call beside its state. Steam's client has
/// the same lines and sounds at the same points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// For the chat with this friend.
    Line(SteamId, CallLine),
    Sound(Chime),
}

struct Active {
    target: CallTarget,
    phase: CallPhase,
    voice_chat: Option<u64>,
    /// We picked up their call (so there's no ringing step).
    answered: bool,
    /// One of the two picked up, or we were in the call or channel. From then on
    /// its number stands, and another attempt needs no ringing.
    agreed: bool,
    /// Steam was asked to ring or to join, so it has to hear when we go. Another
    /// attempt changes nothing about that.
    told: bool,
    /// How many times in a row the audio connection failed.
    failures: u32,
    engine_up: bool,
    session: Option<Session>,
    join_started: bool,
    joined: bool,
    people: BTreeMap<SteamId, Participant>,
    roster: Roster,
    no_mic: Option<String>,
    no_speakers: Option<String>,
    /// The friend was in the call and has left it, but not ended it.
    left: bool,
}

/// How long Steam waits before the next attempt, by how many have failed.
fn wait(failures: u32) -> Duration {
    Duration::from_millis(match failures {
        0 => 250,
        1..=2 => 1_000,
        3..=4 => 5_000,
        5..=9 => 10_000,
        10..=14 => 30_000,
        _ => 60_000,
    })
}

pub struct Machine {
    me: SteamId,
    /// Bumped per call, so late answers about an old call are ignored.
    generation: u64,
    active: Option<Active>,
    incoming: Vec<(SteamId, u64)>,
    muted: bool,
    deaf: bool,
    ringing: bool,
    /// Calls of friends don't get through.
    dnd: bool,
    news: Vec<News>,
    pub settings: VoiceSettings,
}

impl Machine {
    pub fn new(me: SteamId, settings: VoiceSettings) -> Self {
        Self { me, generation: 0, active: None, incoming: Vec::new(), muted: false, deaf: false, ringing: false, dnd: false, news: Vec::new(), settings }
    }

    pub fn set_me(&mut self, me: SteamId) {
        self.me = me;
    }

    pub fn me(&self) -> SteamId {
        self.me
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn muted(&self) -> bool {
        self.muted
    }

    pub fn deaf(&self) -> bool {
        self.deaf
    }

    /// There is a call, or one is being made.
    pub fn has_call(&self) -> bool {
        self.active.is_some()
    }

    /// The call is in a channel of a group.
    pub fn in_room(&self) -> bool {
        self.active.as_ref().is_some_and(|a| matches!(a.target, CallTarget::Room { .. }))
    }

    /// What there is to hear and to read since the last time.
    pub fn take_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.news)
    }

    /// What the app shows.
    pub fn state(&self) -> VoiceState {
        let call = self.active.as_ref().map(|a| Call {
            target: a.target,
            phase: a.phase,
            people: a.people.values().cloned().collect(),
            muted: self.muted,
            deaf: self.deaf,
            mic_problem: a.no_mic.clone(),
            speaker_problem: a.no_speakers.clone(),
            mine: !a.answered,
            agreed: a.agreed,
            again: a.failures > 0 && a.phase == CallPhase::Connecting,
            left: a.left,
        });
        VoiceState { call, incoming: self.incoming.iter().map(|(f, _)| *f).collect() }
    }

    pub fn handle(&mut self, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Op(op) => self.op(op, &mut out),
            Input::Notice(n) => self.notice(n, &mut out),
            Input::Engine(e) => self.engine(e, &mut out),
            Input::Reply(r) => self.reply(r, &mut out),
            Input::RingTimeout => {
                if self.active.as_ref().is_some_and(|a| a.phase == CallPhase::Ringing) {
                    self.finish(CallEnd::NoAnswer, true, &mut out);
                }
            }
            Input::Broken(why) => self.fail(why, &mut out),
            Input::Retry => match self.active.as_ref().map(|a| (a.target, a.answered, a.voice_chat)) {
                None => {}
                // Steam picks up again first.
                Some((CallTarget::Friend(friend), true, Some(voice_chat))) => out.push(Action::AnswerCall { friend, voice_chat, accept: true }),
                Some(_) => out.push(Action::Connect),
            },
            Input::ConnectTimeout => {
                if self.active.as_ref().is_some_and(|a| !a.join_started) {
                    self.fail("The voice server did not answer".into(), &mut out);
                }
            }
            Input::Idle => self.finish(CallEnd::Idle, true, &mut out),
            Input::Disconnected => {
                self.incoming.clear();
                if self.active.is_some() {
                    self.finish(CallEnd::Failed("The connection to Steam was lost".into()), false, &mut out);
                }
            }
        }
        // Ring while a friend is calling (and you're not already talking to
        // someone), or while you wait for them to pick up.
        let in_call = self.active.as_ref().is_some_and(|a| a.phase == CallPhase::InCall);
        let waiting = self.active.as_ref().is_some_and(|a| a.phase == CallPhase::Ringing);
        let ring = waiting || (!self.incoming.is_empty() && !in_call);
        if ring != self.ringing {
            self.ringing = ring;
            out.push(Action::Ring(ring));
        }
        out
    }

    fn op(&mut self, op: VoiceOp, out: &mut Vec<Action>) {
        match op {
            VoiceOp::CallFriend(friend) => {
                // They're already calling you: this picks up.
                if let Some(voice_chat) = self.incoming.iter().find(|(f, _)| *f == friend).map(|(_, v)| *v) {
                    self.accept(friend, voice_chat, out);
                } else if self.active.as_ref().is_none_or(|a| a.target != CallTarget::Friend(friend)) {
                    self.start(CallTarget::Friend(friend), out);
                    out.push(Action::Connect);
                }
            }
            VoiceOp::JoinRoom { group, room } => {
                let target = CallTarget::Room { group, room };
                if self.active.as_ref().is_none_or(|a| a.target != target) {
                    self.start(target, out);
                    out.push(Action::Connect);
                }
            }
            VoiceOp::Accept(friend) => {
                if let Some(voice_chat) = self.incoming.iter().find(|(f, _)| *f == friend).map(|(_, v)| *v) {
                    self.accept(friend, voice_chat, out);
                }
            }
            VoiceOp::Decline(friend) => {
                if let Some(i) = self.incoming.iter().position(|(f, _)| *f == friend) {
                    let (friend, voice_chat) = self.incoming.remove(i);
                    self.news.push(News::Line(friend, CallLine::EndedBy(self.me)));
                    out.push(Action::AnswerCall { friend, voice_chat, accept: false });
                }
            }
            VoiceOp::Leave => {
                if self.active.is_some() {
                    self.finish(CallEnd::Finished, true, out);
                }
            }
            VoiceOp::SetMuted(muted) => self.set_muted(muted, out),
            VoiceOp::SetDeaf(deaf) => self.set_deaf(deaf, out),
            VoiceOp::SetPersonVolume(who, volume) => {
                self.settings.set_volume(who, volume);
                let volume = self.settings.volume_of(who);
                if let Some(ssrc) = self.active.as_ref().and_then(|a| a.roster.ssrc_of(account(who))) {
                    out.push(Action::PersonGain(ssrc, volume));
                }
                out.push(Action::SaveSettings);
            }
            VoiceOp::SetSettings(new) => {
                let old = std::mem::replace(&mut self.settings, new);
                out.push(Action::Tune);
                // As in Steam, a volume of nothing mutes, and any other one that
                // is chosen while muted ends that.
                let (input, output) = (self.settings.input_volume, self.settings.output_volume);
                if input != old.input_volume && (input == 0.0) != self.muted {
                    self.set_muted(input == 0.0, out);
                }
                if output != old.output_volume && (output == 0.0) != self.deaf {
                    self.set_deaf(output == 0.0, out);
                }
                out.push(Action::SaveSettings);
            }
            VoiceOp::DoNotDisturb(on) => self.dnd = on,
            // None of them has to do with a call.
            VoiceOp::NewRoom { .. } | VoiceOp::ListDevices | VoiceOp::MicTest(_) => {}
        }
    }

    fn set_muted(&mut self, muted: bool, out: &mut Vec<Action>) {
        self.muted = muted;
        out.push(Action::Mute(muted));
        self.send_status(out);
    }

    fn set_deaf(&mut self, deaf: bool, out: &mut Vec<Action>) {
        self.deaf = deaf;
        out.push(Action::Deaf(deaf));
        self.send_status(out);
    }

    /// By the key in the microphone test, or from the start because the settings
    /// could not be read.
    pub fn muted_elsewhere(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Replace any call with a new one.
    fn start(&mut self, target: CallTarget, out: &mut Vec<Action>) {
        if self.active.is_some() {
            self.finish(CallEnd::Finished, true, out);
        }
        self.generation += 1;
        self.active = Some(Active {
            target,
            phase: CallPhase::Connecting,
            voice_chat: None,
            answered: false,
            agreed: false,
            told: false,
            failures: 0,
            engine_up: false,
            session: None,
            join_started: false,
            joined: false,
            people: BTreeMap::new(),
            roster: Roster::default(),
            no_mic: None,
            no_speakers: None,
            left: false,
        });
    }

    /// Pick up: Steam hears first, then the audio connection is set up.
    fn accept(&mut self, friend: SteamId, voice_chat: u64, out: &mut Vec<Action>) {
        self.incoming.retain(|(f, _)| *f != friend);
        if self.active.as_ref().is_some_and(|a| a.target == CallTarget::Friend(friend)) {
            // We were calling them too. Ending that would end theirs: Steam
            // knows a call between two people by the people.
            self.active = None;
            out.push(Action::Transmit(false));
            out.push(Action::StopEngine);
        }
        self.start(CallTarget::Friend(friend), out);
        if let Some(a) = &mut self.active {
            a.voice_chat = Some(voice_chat);
            (a.answered, a.agreed, a.told) = (true, true, true);
        }
        out.push(Action::AnswerCall { friend, voice_chat, accept: true });
    }

    /// End the call. `tell_steam` is false when it's already over there.
    fn finish(&mut self, why: CallEnd, tell_steam: bool, out: &mut Vec<Action>) {
        let Some(a) = self.active.take() else { return };
        self.generation += 1;
        if tell_steam && a.told {
            out.push(match a.target {
                CallTarget::Friend(friend) => Action::EndCall(friend),
                CallTarget::Room { group, room } => Action::LeaveRoom { group, room },
            });
        }
        if let CallTarget::Friend(friend) = a.target {
            let line = match why {
                CallEnd::Declined => Some(CallLine::EndedBy(friend)),
                _ if tell_steam => Some(CallLine::EndedBy(self.me)),
                CallEnd::Finished => Some(CallLine::Ended),
                _ => None,
            };
            self.news.extend(line.map(|line| News::Line(friend, line)));
        }
        if why == CallEnd::Declined || why == CallEnd::Finished && !tell_steam && a.agreed {
            self.news.push(News::Sound(Chime::Leave));
        }
        out.push(Action::Transmit(false));
        out.push(Action::StopEngine);
        out.push(Action::Ended(why));
    }

    fn fail(&mut self, why: String, out: &mut Vec<Action>) {
        self.finish(CallEnd::Failed(why), true, out);
    }

    /// The audio connection failed: try again later. Who was in the call stays
    /// on show.
    fn retry(&mut self, why: &str, out: &mut Vec<Action>) {
        let Some(old) = self.active.take() else { return };
        tracing::info!("voice: {why}, attempt {} follows", old.failures + 2);
        self.generation += 1;
        out.push(Action::Transmit(false));
        out.push(Action::StopEngine);
        out.push(Action::RetryIn(wait(old.failures)));
        let mut people = old.people;
        people.values_mut().for_each(|p| p.loud = 0);
        self.active = Some(Active {
            phase: CallPhase::Connecting,
            voice_chat: old.voice_chat.filter(|_| old.agreed),
            failures: old.failures + 1,
            engine_up: false,
            session: None,
            join_started: false,
            joined: false,
            people,
            roster: Roster::default(),
            no_mic: None,
            no_speakers: None,
            ..old
        });
    }

    fn engine(&mut self, e: EngineEvent, out: &mut Vec<Action>) {
        let me = self.me;
        let Some(a) = &mut self.active else { return };
        match e {
            EngineEvent::Connected => {
                a.engine_up = true;
                self.try_join(out);
            }
            EngineEvent::Mic(works) => {
                a.no_mic = works.err();
                self.send_status(out);
            }
            EngineEvent::Speakers(work) => a.no_speakers = work.err(),
            EngineEvent::Talking(list) => {
                let talking: Vec<(SteamId, u8)> = list.iter().filter_map(|(s, loud)| Some((if *s == ME { me } else { a.roster.account(*s).map(person)? }, *loud))).collect();
                for p in a.people.values_mut() {
                    p.loud = talking.iter().find(|t| t.0 == p.steam_id).map_or(0, |t| t.1);
                }
            }
            EngineEvent::Muted(muted) => {
                self.muted = muted;
                self.send_status(out);
            }
            EngineEvent::Failed(why) => self.retry(&why, out),
        }
    }

    /// Join once the audio connection works on both sides.
    fn try_join(&mut self, out: &mut Vec<Action>) {
        let Some(a) = &mut self.active else { return };
        let (true, Some(session), false) = (a.engine_up, a.session, a.join_started) else { return };
        a.join_started = true;
        match a.target {
            CallTarget::Room { group, room } => {
                a.told = true;
                out.push(Action::JoinRoom { group, room });
            }
            CallTarget::Friend(friend) => {
                // Known already: we picked up, or were in it before a failure.
                if let Some(voice_chat) = a.voice_chat {
                    out.push(Action::Report { voice_chat, session });
                } else {
                    a.phase = CallPhase::Ringing;
                    a.told = true;
                    out.push(Action::RequestCall(friend));
                    out.push(Action::RingTimer);
                }
            }
        }
    }

    fn reply(&mut self, r: Reply, out: &mut Vec<Action>) {
        if self.active.is_none() {
            return;
        }
        match r {
            Reply::Offer(Ok(answer)) => out.push(Action::StartEngine { answer }),
            Reply::Answered(Ok(())) => out.push(Action::Connect),
            Reply::Joined(Ok(voice_chat)) => {
                let Some(a) = &mut self.active else { return };
                a.voice_chat = Some(voice_chat);
                if let Some(session) = a.session {
                    out.push(Action::Report { voice_chat, session });
                }
            }
            Reply::Requested(Ok(voice_chat)) => {
                if let Some(a) = &mut self.active {
                    a.voice_chat = a.voice_chat.or(Some(voice_chat));
                    if let CallTarget::Friend(friend) = a.target {
                        self.news.push(News::Line(friend, CallLine::Called));
                    }
                }
            }
            Reply::Reported(Ok(())) => {
                let me = self.me;
                let Some(a) = &mut self.active else { return };
                a.phase = CallPhase::InCall;
                (a.joined, a.agreed) = (true, true);
                a.failures = 0;
                a.people.entry(me).or_insert(Participant { steam_id: me, ..Default::default() });
                let speakers = a.roster.ssrcs();
                if !speakers.is_empty() {
                    out.push(Action::Speakers(speakers));
                }
                out.push(Action::Transmit(true));
                self.send_status(out);
            }
            Reply::Offer(Err(e)) | Reply::Reported(Err(e)) => self.retry(&e.why, out),
            Reply::Joined(Err(e)) if e.maybe_later => self.retry(&e.why, out),
            Reply::Answered(Err(e)) | Reply::Joined(Err(e)) | Reply::Requested(Err(e)) => self.fail(e.why, out),
        }
    }

    fn send_status(&self, out: &mut Vec<Action>) {
        if let Some(a) = &self.active
            && a.joined
            && let Some(voice_chat) = a.voice_chat
        {
            out.push(Action::SendStatus { voice_chat, muted: self.muted, deaf: self.deaf, no_mic: a.no_mic.is_some() });
        }
    }

    /// Is this about the call we're in?
    fn is_ours(&self, voice_chat: u64) -> bool {
        self.active.as_ref().is_some_and(|a| a.voice_chat == Some(voice_chat))
    }

    fn notice(&mut self, n: Notice, out: &mut Vec<Action>) {
        match n {
            Notice::SessionConnected(session) => {
                if let Some(a) = &mut self.active {
                    a.session = Some(session);
                    self.try_join(out);
                }
            }
            Notice::Remote { kind, version, streams } => {
                let volumes: Vec<(u32, f32)> = streams.iter().map(|(s, acct)| (*s, self.settings.volume_of(person(*acct)))).collect();
                let Some(a) = &mut self.active else { return };
                a.roster.set(streams);
                out.push(Action::Speakers(a.roster.ssrcs()));
                out.extend(volumes.into_iter().map(|(s, v)| Action::PersonGain(s, v)));
                if kind == "offer"
                    && let Some(session) = a.session
                {
                    out.push(Action::Acknowledge { version, session });
                }
            }
            Notice::CallRequested { voice_chat, from } => {
                // You're both calling each other: that's a call.
                if self.active.as_ref().is_some_and(|a| a.target == CallTarget::Friend(from)) {
                    self.accept(from, voice_chat, out);
                    return;
                }
                if self.dnd {
                    return;
                }
                self.news.push(News::Line(from, CallLine::Calls));
                if let Some(ringing) = self.incoming.iter_mut().find(|(f, _)| *f == from) {
                    // They began again, and wait in the new call.
                    ringing.1 = voice_chat;
                } else {
                    self.incoming.push((from, voice_chat));
                }
            }
            Notice::CallResponse { voice_chat, from, accepted } => {
                let Some(a) = &mut self.active else { return };
                // It also counts while our connection is being made again.
                if a.target != CallTarget::Friend(from) || !a.told || a.agreed || a.voice_chat.is_some_and(|v| v != voice_chat) {
                    return;
                }
                if accepted {
                    self.news.push(News::Sound(Chime::Join));
                    a.voice_chat = Some(voice_chat);
                    a.agreed = true;
                    if a.phase == CallPhase::Ringing
                        && let Some(session) = a.session
                    {
                        out.push(Action::Report { voice_chat, session });
                    }
                    a.phase = CallPhase::Connecting;
                } else {
                    self.finish(CallEnd::Declined, true, out);
                }
            }
            Notice::UserJoined { voice_chat, user } => {
                if self.is_ours(voice_chat)
                    && let Some(a) = &mut self.active
                {
                    a.left &= a.target != CallTarget::Friend(user);
                    if matches!(a.target, CallTarget::Room { .. }) && user != self.me && !a.people.contains_key(&user) {
                        self.news.push(News::Sound(Chime::Join));
                    }
                    a.people.entry(user).or_insert(Participant { steam_id: user, ..Default::default() });
                }
            }
            Notice::UserLeft { voice_chat, user } => {
                if self.is_ours(voice_chat)
                    && user != self.me
                    && let Some(a) = &mut self.active
                {
                    a.left |= a.target == CallTarget::Friend(user);
                    if a.people.remove(&user).is_some() && matches!(a.target, CallTarget::Room { .. }) {
                        self.news.push(News::Sound(Chime::Leave));
                    }
                }
            }
            Notice::Status { voice_chat, user, muted, deaf, no_mic } => {
                if self.is_ours(voice_chat)
                    && let Some(a) = &mut self.active
                {
                    let p = a.people.entry(user).or_insert(Participant { steam_id: user, ..Default::default() });
                    (p.muted, p.deaf, p.no_mic) = (muted, deaf, no_mic);
                }
            }
            Notice::Ended { voice_chat } => {
                for (friend, _) in self.incoming.extract_if(.., |(_, v)| *v == voice_chat) {
                    self.news.push(News::Line(friend, CallLine::EndedBy(friend)));
                    self.news.push(News::Sound(Chime::Leave));
                }
                if self.is_ours(voice_chat) {
                    self.finish(CallEnd::Finished, false, out);
                }
            }
            Notice::Rejoin { group, room } => {
                let target = CallTarget::Room { group, room };
                if self.active.as_ref().is_some_and(|a| a.target == target) {
                    // Steam moved the channel to a new voice session.
                    let Some(old) = self.active.take() else { return };
                    self.generation += 1;
                    out.push(Action::Transmit(false));
                    out.push(Action::StopEngine);
                    self.start(target, out);
                    if let Some(a) = &mut self.active {
                        a.told = old.told;
                    }
                    out.push(Action::Connect);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::voice::{TalkMode, TalkKey};

    const ME_ID: SteamId = person(1);
    const FRIEND: SteamId = person(2);
    const OTHER: SteamId = person(3);
    const SESSION: Session = Session { ssrc: 9, client_ip: 1, client_port: 2, server_ip: 3, server_port: 4 };
    const ROOM: CallTarget = CallTarget::Room { group: 10, room: 20 };

    fn machine() -> Machine {
        Machine::new(ME_ID, VoiceSettings::default())
    }

    fn op(m: &mut Machine, o: VoiceOp) -> Vec<Action> {
        m.handle(Input::Op(o))
    }

    fn notice(m: &mut Machine, n: Notice) -> Vec<Action> {
        m.handle(Input::Notice(n))
    }

    fn reply(m: &mut Machine, r: Reply) -> Vec<Action> {
        m.handle(Input::Reply(r))
    }

    /// Answer and audio up, both sides.
    fn link_up(m: &mut Machine) -> Vec<Action> {
        let a = reply(m, Reply::Offer(Ok("answer".into())));
        assert_eq!(a, [Action::StartEngine { answer: "answer".into() }]);
        assert!(m.handle(Input::Engine(EngineEvent::Connected)).is_empty(), "waits for Steam to confirm too");
        notice(m, Notice::SessionConnected(SESSION))
    }

    fn in_room(m: &mut Machine) {
        assert_eq!(op(m, VoiceOp::JoinRoom { group: 10, room: 20 }), [Action::Connect]);
        assert_eq!(link_up(m), [Action::JoinRoom { group: 10, room: 20 }]);
        assert_eq!(reply(m, Reply::Joined(Ok(77))), [Action::Report { voice_chat: 77, session: SESSION }]);
        reply(m, Reply::Reported(Ok(())));
    }

    fn phase(m: &Machine) -> Option<CallPhase> {
        m.state().call.map(|c| c.phase)
    }

    #[test]
    fn joining_a_channel_goes_step_by_step() {
        let mut m = machine();
        assert_eq!(op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 }), [Action::Connect]);
        assert_eq!(phase(&m), Some(CallPhase::Connecting));
        assert_eq!(link_up(&mut m), [Action::JoinRoom { group: 10, room: 20 }]);
        assert_eq!(reply(&mut m, Reply::Joined(Ok(77))), [Action::Report { voice_chat: 77, session: SESSION }]);
        let a = reply(&mut m, Reply::Reported(Ok(())));
        assert_eq!(a, [Action::Transmit(true), Action::SendStatus { voice_chat: 77, muted: false, deaf: false, no_mic: false }]);
        let c = m.state().call.unwrap();
        assert_eq!((c.phase, c.target), (CallPhase::InCall, ROOM));
        assert_eq!(c.people.len(), 1, "you're in it");
    }

    #[test]
    fn the_order_steam_confirms_in_doesnt_matter() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        reply(&mut m, Reply::Offer(Ok("answer".into())));
        assert!(notice(&mut m, Notice::SessionConnected(SESSION)).is_empty());
        assert_eq!(m.handle(Input::Engine(EngineEvent::Connected)), [Action::JoinRoom { group: 10, room: 20 }]);
    }

    #[test]
    fn calling_a_friend_rings_until_they_pick_up() {
        let mut m = machine();
        assert_eq!(op(&mut m, VoiceOp::CallFriend(FRIEND)), [Action::Connect]);
        let a = link_up(&mut m);
        assert_eq!(a, [Action::RequestCall(FRIEND), Action::RingTimer, Action::Ring(true)]);
        assert_eq!(phase(&m), Some(CallPhase::Ringing));
        assert!(reply(&mut m, Reply::Requested(Ok(55))).is_empty());
        // No microphone goes out while it rings.
        let a = notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: true });
        assert_eq!(a, [Action::Report { voice_chat: 55, session: SESSION }, Action::Ring(false)]);
        let a = reply(&mut m, Reply::Reported(Ok(())));
        assert!(a.contains(&Action::Transmit(true)));
        assert_eq!(phase(&m), Some(CallPhase::InCall));
    }

    #[test]
    fn a_declined_call_ends() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        let a = notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: false });
        assert!(a.contains(&Action::EndCall(FRIEND)));
        assert!(a.contains(&Action::StopEngine));
        assert!(a.contains(&Action::Ended(CallEnd::Declined)));
        assert!(a.contains(&Action::Ring(false)));
        assert!(m.state().call.is_none());
    }

    #[test]
    fn nobody_picks_up() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        let a = m.handle(Input::RingTimeout);
        assert!(a.contains(&Action::Ended(CallEnd::NoAnswer)));
        assert!(a.contains(&Action::EndCall(FRIEND)));
    }

    #[test]
    fn a_ring_timeout_doesnt_end_a_call_in_progress() {
        let mut m = machine();
        in_room(&mut m);
        assert!(m.handle(Input::RingTimeout).is_empty());
        assert_eq!(phase(&m), Some(CallPhase::InCall));
    }

    #[test]
    fn someone_elses_answer_is_ignored() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        assert!(notice(&mut m, Notice::CallResponse { voice_chat: 55, from: OTHER, accepted: true }).is_empty());
        assert!(notice(&mut m, Notice::CallResponse { voice_chat: 66, from: FRIEND, accepted: true }).is_empty());
        assert_eq!(phase(&m), Some(CallPhase::Ringing));
    }

    #[test]
    fn picking_up_tells_steam_first() {
        let mut m = machine();
        let a = notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        assert_eq!(a, [Action::Ring(true)]);
        assert_eq!(m.state().incoming, [FRIEND]);
        let a = op(&mut m, VoiceOp::Accept(FRIEND));
        assert_eq!(a, [Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: true }, Action::Ring(false)]);
        assert!(m.state().incoming.is_empty());
        assert_eq!(reply(&mut m, Reply::Answered(Ok(()))), [Action::Connect]);
        assert_eq!(link_up(&mut m), [Action::Report { voice_chat: 55, session: SESSION }], "no ringing step");
        reply(&mut m, Reply::Reported(Ok(())));
        assert_eq!(phase(&m), Some(CallPhase::InCall));
    }

    #[test]
    fn declining_only_answers_steam() {
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        let a = op(&mut m, VoiceOp::Decline(FRIEND));
        assert_eq!(a, [Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: false }, Action::Ring(false)]);
        assert!(m.state().call.is_none() && m.state().incoming.is_empty());
    }

    #[test]
    fn a_caller_who_gives_up_stops_the_ringing() {
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        assert_eq!(notice(&mut m, Notice::Ended { voice_chat: 55 }), [Action::Ring(false)]);
        assert!(m.state().incoming.is_empty());
    }

    #[test]
    fn calling_someone_who_is_calling_you_picks_up() {
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        let a = op(&mut m, VoiceOp::CallFriend(FRIEND));
        assert!(a.contains(&Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: true }));
    }

    #[test]
    fn calling_each_other_at_once_connects() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        let a = notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        assert_eq!(a, [Action::Transmit(false), Action::StopEngine, Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: true }, Action::Ring(false)], "nothing ends");
        assert_eq!(phase(&m), Some(CallPhase::Connecting));
    }

    #[test]
    fn a_call_while_youre_talking_doesnt_ring_or_interrupt() {
        let mut m = machine();
        in_room(&mut m);
        assert!(notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND }).is_empty());
        assert_eq!(m.state().incoming, [FRIEND]);
        assert_eq!(phase(&m), Some(CallPhase::InCall));
    }

    #[test]
    fn picking_up_leaves_the_channel_youre_in() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        let a = op(&mut m, VoiceOp::Accept(FRIEND));
        assert!(a.contains(&Action::LeaveRoom { group: 10, room: 20 }));
        assert!(a.contains(&Action::StopEngine));
        assert!(a.contains(&Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: true }));
        assert_eq!(m.state().call.unwrap().target, CallTarget::Friend(FRIEND));
    }

    #[test]
    fn leaving_a_channel_tells_steam_and_stops_audio() {
        let mut m = machine();
        in_room(&mut m);
        let a = op(&mut m, VoiceOp::Leave);
        assert_eq!(a, [Action::LeaveRoom { group: 10, room: 20 }, Action::Transmit(false), Action::StopEngine, Action::Ended(CallEnd::Finished)]);
        assert!(m.state().call.is_none());
    }

    #[test]
    fn hanging_up_before_joining_tells_steam_nothing() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        let a = op(&mut m, VoiceOp::Leave);
        assert!(!a.iter().any(|x| matches!(x, Action::LeaveRoom { .. })));
        assert!(a.contains(&Action::StopEngine));
    }

    #[test]
    fn late_replies_after_leaving_do_nothing() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        op(&mut m, VoiceOp::Leave);
        assert!(reply(&mut m, Reply::Offer(Ok("answer".into()))).is_empty());
        assert!(reply(&mut m, Reply::Joined(Ok(77))).is_empty());
    }

    #[test]
    fn each_call_gets_a_new_generation() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        let g = m.generation();
        op(&mut m, VoiceOp::Leave);
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        assert!(m.generation() > g);
    }

    #[test]
    fn who_is_who_comes_from_steam() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::UserJoined { voice_chat: 77, user: FRIEND });
        let a = notice(&mut m, Notice::Remote { kind: "offer".into(), version: 3, streams: vec![(500, 2)] });
        assert_eq!(a, [Action::Speakers(vec![500]), Action::PersonGain(500, 1.0), Action::Acknowledge { version: 3, session: SESSION }]);
        m.handle(Input::Engine(EngineEvent::Talking(vec![(ME, 30), (500, 80)])));
        let c = m.state().call.unwrap();
        assert_eq!(c.people.iter().map(|p| p.loud).collect::<Vec<_>>(), [30, 80]);
        m.handle(Input::Engine(EngineEvent::Talking(vec![(500, 80)])));
        let c = m.state().call.unwrap();
        assert_eq!(c.people.iter().find(|p| p.steam_id == ME_ID).unwrap().loud, 0);
    }

    #[test]
    fn saved_volumes_apply_when_someone_shows_up() {
        let mut s = VoiceSettings::default();
        s.set_volume(FRIEND, 2.0);
        let mut m = Machine::new(ME_ID, s);
        in_room(&mut m);
        let a = notice(&mut m, Notice::Remote { kind: "answer".into(), version: 1, streams: vec![(500, 2)] });
        assert!(a.contains(&Action::PersonGain(500, 2.0)));
        assert!(!a.iter().any(|x| matches!(x, Action::Acknowledge { .. })), "only an offer gets confirmed");
    }

    #[test]
    fn changing_a_persons_volume_applies_right_away() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::Remote { kind: "answer".into(), version: 1, streams: vec![(500, 2)] });
        let a = op(&mut m, VoiceOp::SetPersonVolume(FRIEND, 0.5));
        assert_eq!(a, [Action::PersonGain(500, 0.5), Action::SaveSettings]);
        assert_eq!(m.settings.volume_of(FRIEND), 0.5);
    }

    #[test]
    fn mute_and_deafen_are_announced_and_carry_over() {
        let mut m = machine();
        in_room(&mut m);
        let a = op(&mut m, VoiceOp::SetMuted(true));
        assert_eq!(a, [Action::Mute(true), Action::SendStatus { voice_chat: 77, muted: true, deaf: false, no_mic: false }]);
        let a = op(&mut m, VoiceOp::SetDeaf(true));
        assert_eq!(a, [Action::Deaf(true), Action::SendStatus { voice_chat: 77, muted: true, deaf: true, no_mic: false }]);
        op(&mut m, VoiceOp::Leave);
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        let c = m.state().call.unwrap();
        assert!(c.muted && c.deaf, "still muted in the next call");
    }

    #[test]
    fn muting_outside_a_call_sends_nothing_to_steam() {
        let mut m = machine();
        assert_eq!(op(&mut m, VoiceOp::SetMuted(true)), [Action::Mute(true)]);
    }

    #[test]
    fn other_peoples_status_shows() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::Status { voice_chat: 77, user: FRIEND, muted: true, deaf: true, no_mic: false });
        let c = m.state().call.unwrap();
        let p = c.people.iter().find(|p| p.steam_id == FRIEND).unwrap();
        assert!(p.muted && p.deaf);
        notice(&mut m, Notice::UserLeft { voice_chat: 77, user: FRIEND });
        assert_eq!(m.state().call.unwrap().people.len(), 1);
    }

    #[test]
    fn news_about_another_call_is_ignored() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::UserJoined { voice_chat: 999, user: FRIEND });
        notice(&mut m, Notice::Status { voice_chat: 999, user: OTHER, muted: true, deaf: false, no_mic: false });
        assert_eq!(m.state().call.unwrap().people.len(), 1);
        assert!(notice(&mut m, Notice::Ended { voice_chat: 999 }).is_empty());
        assert_eq!(phase(&m), Some(CallPhase::InCall));
    }

    #[test]
    fn steam_ending_the_call_stops_it_without_answering_back() {
        let mut m = machine();
        in_room(&mut m);
        let a = notice(&mut m, Notice::Ended { voice_chat: 77 });
        assert_eq!(a, [Action::Transmit(false), Action::StopEngine, Action::Ended(CallEnd::Finished)]);
    }

    #[test]
    fn steam_moving_a_channel_rejoins_it() {
        let mut m = machine();
        in_room(&mut m);
        let a = notice(&mut m, Notice::Rejoin { group: 10, room: 20 });
        assert_eq!(a, [Action::Transmit(false), Action::StopEngine, Action::Connect]);
        assert_eq!(phase(&m), Some(CallPhase::Connecting));
        assert!(notice(&mut m, Notice::Rejoin { group: 1, room: 2 }).is_empty());
    }

    fn no(why: &str, maybe_later: bool) -> Refusal {
        Refusal { why: why.into(), maybe_later }
    }

    #[test]
    fn a_failed_connection_is_tried_again_at_steams_pace() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        let mut waits = Vec::new();
        for i in 0..17 {
            let a = if i % 2 == 0 { reply(&mut m, Reply::Offer(Err(no("refused", false)))) } else { m.handle(Input::Engine(EngineEvent::Failed("no answer".into()))) };
            let [Action::Transmit(false), Action::StopEngine, Action::RetryIn(after)] = a[..] else { panic!("{a:?}") };
            waits.push(after.as_millis());
            assert_eq!(phase(&m), Some(CallPhase::Connecting));
            assert_eq!(m.handle(Input::Retry), [Action::Connect]);
        }
        assert_eq!(waits, [250, 1_000, 1_000, 5_000, 5_000, 10_000, 10_000, 10_000, 10_000, 10_000, 30_000, 30_000, 30_000, 30_000, 30_000, 60_000, 60_000]);
        // One that works starts the count anew.
        link_up(&mut m);
        reply(&mut m, Reply::Joined(Ok(77)));
        reply(&mut m, Reply::Reported(Ok(())));
        assert!(m.handle(Input::Engine(EngineEvent::Failed("cut".into()))).contains(&Action::RetryIn(wait(0))));
    }

    #[test]
    fn hanging_up_ends_the_attempts() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        reply(&mut m, Reply::Offer(Err(no("refused", false))));
        let g = m.generation();
        op(&mut m, VoiceOp::Leave);
        assert!(m.generation() > g, "the retry belongs to a call that is over");
        assert!(m.handle(Input::Retry).is_empty());
    }

    #[test]
    fn a_call_that_was_cut_goes_on_without_ringing() {
        // The one who called.
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: true });
        reply(&mut m, Reply::Reported(Ok(())));
        m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
        assert_eq!(m.state().call.unwrap().people.len(), 1, "the people stay on show");
        assert_eq!(m.handle(Input::Retry), [Action::Connect]);
        assert_eq!(link_up(&mut m), [Action::Report { voice_chat: 55, session: SESSION }]);

        // The one who picked up.
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        op(&mut m, VoiceOp::Accept(FRIEND));
        reply(&mut m, Reply::Answered(Ok(())));
        reply(&mut m, Reply::Offer(Err(no("refused", false))));
        assert_eq!(m.handle(Input::Retry), [Action::AnswerCall { friend: FRIEND, voice_chat: 55, accept: true }]);
        assert_eq!(reply(&mut m, Reply::Answered(Ok(()))), [Action::Connect]);
    }

    #[test]
    fn a_call_that_was_on_does_not_ring_again_after_two_failures_in_a_row() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: true });
        reply(&mut m, Reply::Reported(Ok(())));
        for _ in 0..3 {
            m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
            assert_eq!(m.handle(Input::Retry), [Action::Connect]);
        }
        assert_eq!(link_up(&mut m), [Action::Report { voice_chat: 55, session: SESSION }]);

        let mut m = machine();
        in_room(&mut m);
        for _ in 0..3 {
            m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
            m.handle(Input::Retry);
        }
        assert_eq!(link_up(&mut m), [Action::JoinRoom { group: 10, room: 20 }]);
        assert_eq!(m.state().call.unwrap().people.len(), 1, "the people stay on show");
    }

    #[test]
    fn hanging_up_between_two_attempts_is_told_to_steam() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        for _ in 0..2 {
            m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
        }
        assert!(op(&mut m, VoiceOp::Leave).contains(&Action::EndCall(FRIEND)), "or they ring on");

        for moved in [false, true] {
            let mut m = machine();
            in_room(&mut m);
            if moved {
                notice(&mut m, Notice::Rejoin { group: 10, room: 20 });
            } else {
                m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
            }
            assert!(op(&mut m, VoiceOp::Leave).contains(&Action::LeaveRoom { group: 10, room: 20 }));
        }
    }

    #[test]
    fn an_answer_between_two_attempts_counts() {
        let cut_while_ringing = || {
            let mut m = machine();
            op(&mut m, VoiceOp::CallFriend(FRIEND));
            link_up(&mut m);
            reply(&mut m, Reply::Requested(Ok(55)));
            m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
            m
        };
        let mut m = cut_while_ringing();
        let a = notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: false });
        assert!(a.contains(&Action::Ended(CallEnd::Declined)));
        assert!(m.handle(Input::Retry).is_empty(), "they aren't rung again");

        let mut m = cut_while_ringing();
        assert!(notice(&mut m, Notice::CallResponse { voice_chat: 55, from: FRIEND, accepted: true }).is_empty());
        m.handle(Input::Retry);
        assert_eq!(link_up(&mut m), [Action::Report { voice_chat: 55, session: SESSION }]);
    }

    #[test]
    fn a_friend_who_rings_again_waits_in_the_new_call() {
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        notice(&mut m, Notice::CallRequested { voice_chat: 56, from: FRIEND });
        assert_eq!(m.state().incoming, [FRIEND]);
        assert!(notice(&mut m, Notice::Ended { voice_chat: 55 }).is_empty(), "the first one is over, the second is not");
        assert!(op(&mut m, VoiceOp::Accept(FRIEND)).contains(&Action::AnswerCall { friend: FRIEND, voice_chat: 56, accept: true }));
    }

    #[test]
    fn a_failure_while_it_rings_rings_again() {
        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        reply(&mut m, Reply::Requested(Ok(55)));
        assert!(m.handle(Input::Engine(EngineEvent::Failed("cut".into()))).contains(&Action::Ring(false)));
        m.handle(Input::Retry);
        assert_eq!(link_up(&mut m), [Action::RequestCall(FRIEND), Action::RingTimer, Action::Ring(true)]);
    }

    #[test]
    fn what_steam_refuses_ends_the_call_with_the_reason() {
        let joining = || {
            let mut m = machine();
            op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
            link_up(&mut m);
            m
        };
        let ended = Action::Ended(CallEnd::Failed("not allowed".into()));
        let mut m = joining();
        assert!(reply(&mut m, Reply::Joined(Err(no("not allowed", false)))).contains(&ended));
        assert!(m.state().call.is_none());
        let mut m = joining();
        assert!(reply(&mut m, Reply::Joined(Err(no("busy", true)))).contains(&Action::RetryIn(wait(0))));

        let mut m = machine();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        link_up(&mut m);
        assert!(reply(&mut m, Reply::Requested(Err(no("not allowed", true)))).contains(&ended));
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        assert!(m.handle(Input::Broken("not allowed".into())).contains(&ended));
    }

    #[test]
    fn steam_that_never_confirms_ends_the_attempt() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        assert!(m.handle(Input::ConnectTimeout).iter().any(|a| matches!(a, Action::Ended(CallEnd::Failed(_)))));
        let mut m = machine();
        in_room(&mut m);
        assert!(m.handle(Input::ConnectTimeout).is_empty());
    }

    #[test]
    fn the_key_mutes_and_the_others_are_told() {
        let mut m = machine();
        in_room(&mut m);
        let a = m.handle(Input::Engine(EngineEvent::Muted(true)));
        assert_eq!(a, [Action::SendStatus { voice_chat: 77, muted: true, deaf: false, no_mic: false }]);
        assert!(m.muted());
    }

    #[test]
    fn losing_steam_ends_the_call_quietly() {
        let mut m = machine();
        in_room(&mut m);
        notice(&mut m, Notice::CallRequested { voice_chat: 55, from: FRIEND });
        let a = m.handle(Input::Disconnected);
        assert!(!a.iter().any(|x| matches!(x, Action::LeaveRoom { .. })), "can't reach Steam anyway");
        assert!(a.iter().any(|x| matches!(x, Action::Ended(CallEnd::Failed(_)))));
        assert!(m.state().incoming.is_empty());
    }

    #[test]
    fn no_microphone_is_reported_to_others() {
        let mut m = machine();
        op(&mut m, VoiceOp::JoinRoom { group: 10, room: 20 });
        m.handle(Input::Engine(EngineEvent::Mic(Err("none".into()))));
        link_up(&mut m);
        reply(&mut m, Reply::Joined(Ok(77)));
        let a = reply(&mut m, Reply::Reported(Ok(())));
        assert!(a.contains(&Action::SendStatus { voice_chat: 77, muted: false, deaf: false, no_mic: true }));
        assert_eq!(m.state().call.unwrap().mic_problem.as_deref(), Some("none"));
        m.handle(Input::Engine(EngineEvent::Speakers(Err("none".into()))));
        assert!(m.state().call.unwrap().speaker_problem.is_some());

        // They were plugged in.
        let a = m.handle(Input::Engine(EngineEvent::Mic(Ok(()))));
        assert_eq!(a, [Action::SendStatus { voice_chat: 77, muted: false, deaf: false, no_mic: false }]);
        m.handle(Input::Engine(EngineEvent::Speakers(Ok(()))));
        let c = m.state().call.unwrap();
        assert_eq!((c.mic_problem, c.speaker_problem), (None, None));
    }

    #[test]
    fn settings_changes_reach_a_running_call() {
        let mut m = machine();
        in_room(&mut m);
        let mut s = m.settings.clone();
        s.input = Some("mic2".into());
        s.output_volume = 0.5;
        s.mode = TalkMode::PushToTalk;
        s.key = Some(TalkKey { name: "F13".into(), label: "F13".into() });
        assert_eq!(op(&mut m, VoiceOp::SetSettings(s.clone())), [Action::Tune, Action::SaveSettings]);
        assert_eq!(m.settings, s);
    }

    #[test]
    fn a_volume_of_nothing_mutes_until_it_is_turned_up() {
        let mut m = machine();
        let mut set = |input: f32, output: f32| {
            let s = VoiceSettings { input_volume: input, output_volume: output, ..m.settings.clone() };
            op(&mut m, VoiceOp::SetSettings(s));
            (m.muted(), m.deaf())
        };
        assert_eq!(set(0.0, 1.0), (true, false));
        assert_eq!(set(0.0, 0.0), (true, true));
        assert_eq!(set(0.4, 0.4), (false, false));
    }

    #[test]
    fn a_call_leaves_lines_and_sounds_as_in_steam() {
        use CallLine::{Called, Calls, Ended, EndedBy};
        let line = |l| News::Line(FRIEND, l);
        let (join, leave) = (News::Sound(Chime::Join), News::Sound(Chime::Leave));
        // They call, and give up, or I do not want to.
        let mut m = machine();
        notice(&mut m, Notice::CallRequested { voice_chat: 5, from: FRIEND });
        assert_eq!(m.take_news(), [line(Calls)]);
        notice(&mut m, Notice::Ended { voice_chat: 5 });
        assert_eq!(m.take_news(), [line(EndedBy(FRIEND)), leave.clone()]);
        notice(&mut m, Notice::CallRequested { voice_chat: 6, from: FRIEND });
        op(&mut m, VoiceOp::Decline(FRIEND));
        assert_eq!(m.take_news(), [line(Calls), line(EndedBy(ME_ID))]);
        // I call: they do not want to, or pick up and hang up later.
        for accepted in [false, true] {
            op(&mut m, VoiceOp::CallFriend(FRIEND));
            link_up(&mut m);
            assert_eq!(m.take_news(), [], "Steam has not rung them yet");
            reply(&mut m, Reply::Requested(Ok(7)));
            assert_eq!(m.take_news(), [line(Called)]);
            notice(&mut m, Notice::CallResponse { voice_chat: 7, from: FRIEND, accepted });
            assert_eq!(m.take_news(), if accepted { vec![join.clone()] } else { vec![line(EndedBy(FRIEND)), leave.clone()] });
        }
        reply(&mut m, Reply::Reported(Ok(())));
        notice(&mut m, Notice::Ended { voice_chat: 7 });
        assert_eq!(m.take_news(), [line(Ended), leave.clone()]);
        // I hang up before they answer.
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        op(&mut m, VoiceOp::Leave);
        assert_eq!(m.take_news(), [line(EndedBy(ME_ID))]);
        // In a channel there are only sounds, and none for myself.
        in_room(&mut m);
        notice(&mut m, Notice::UserJoined { voice_chat: 77, user: ME_ID });
        notice(&mut m, Notice::UserJoined { voice_chat: 77, user: OTHER });
        notice(&mut m, Notice::UserLeft { voice_chat: 77, user: OTHER });
        assert_eq!(m.take_news(), [join, leave]);
        op(&mut m, VoiceOp::Leave);
        assert_eq!(m.take_news(), []);
    }

    #[test]
    fn the_state_tells_who_began_and_who_has_left() {
        let mut m = machine();
        let told = |m: &Machine| m.state().call.map(|c| (c.mine, c.agreed, c.again, c.left)).unwrap();
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        assert_eq!(told(&m), (true, false, false, false));
        m.handle(Input::Engine(EngineEvent::Failed("cut".into())));
        assert_eq!(told(&m), (true, false, true, false));
        op(&mut m, VoiceOp::Leave);

        notice(&mut m, Notice::CallRequested { voice_chat: 5, from: FRIEND });
        op(&mut m, VoiceOp::Accept(FRIEND));
        notice(&mut m, Notice::UserJoined { voice_chat: 5, user: FRIEND });
        assert_eq!(told(&m), (false, true, false, false));
        notice(&mut m, Notice::UserLeft { voice_chat: 5, user: FRIEND });
        assert_eq!(told(&m), (false, true, false, true));
        notice(&mut m, Notice::UserJoined { voice_chat: 5, user: FRIEND });
        assert_eq!(told(&m), (false, true, false, false));
    }

    #[test]
    fn nobody_gets_through_to_somebody_who_wants_no_calls() {
        let mut m = machine();
        op(&mut m, VoiceOp::DoNotDisturb(true));
        assert!(notice(&mut m, Notice::CallRequested { voice_chat: 5, from: FRIEND }).is_empty());
        assert_eq!((m.state(), m.take_news()), (VoiceState::default(), vec![]));
        // Whom I call myself does.
        op(&mut m, VoiceOp::CallFriend(FRIEND));
        assert!(notice(&mut m, Notice::CallRequested { voice_chat: 5, from: FRIEND }).contains(&Action::AnswerCall { friend: FRIEND, voice_chat: 5, accept: true }));
        op(&mut m, VoiceOp::Leave);
        op(&mut m, VoiceOp::DoNotDisturb(false));
        notice(&mut m, Notice::CallRequested { voice_chat: 6, from: FRIEND });
        assert_eq!(m.state().incoming, [FRIEND]);
    }
}
