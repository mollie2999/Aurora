//! Steam voice chat: the calls and notifications that go through the normal
//! Steam connection. The steps of a call are in [`machine`]; this runs them.
//!
//! The audio itself goes to a Valve voice server over a [`Transport`]. There is
//! none yet: until then no call can be made, and a friend's call doesn't ring.

mod machine;
// See the tests of the crate voice: they need libopus.
#[cfg(all(test, target_os = "linux"))]
mod tests;

pub use ::voice::ptt;

use crate::{Event, Sink};
use futures_util::FutureExt;
use ::voice::audio::{Backend, System};
use ::voice::ring::Ringer;
use ::voice::{Description, Engine, EngineConfig, MicTester, TestEvent, Transport};
use machine::{Action, Input, Machine, News, Notice, Refusal, Reply, Session};
use model::SteamId;
use model::voice::{CallPhase, MicTest, MicTestOp, TalkMode, VoiceEvent, VoiceOp, VoiceSettings, VoiceState};
use net::{Connection, Packet};
use proto::webui::*;
use proto::{CChatRoomCreateChatRoomRequest, CChatRoomCreateChatRoomResponse, CChatRoomJoinVoiceChatRequest, CChatRoomJoinVoiceChatResponse, CChatRoomLeaveVoiceChatRequest, CChatRoomLeaveVoiceChatResponse, CChatRoomNotifyShouldRejoinChatRoomVoiceChatNotification};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long Steam gets to confirm the audio connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a call rings before giving up (Steam's five minutes).
const RING_TIMEOUT: Duration = Duration::from_secs(300);
/// How long somebody may be alone in a call without a word. Steam's client looks
/// at the keyboard and the mouse instead of the others, for the same hour.
/// shortcut: Aurora does not know when the player last did something in another
/// program. When it does, go by that, also with others in the call.
const ALONE_TIMEOUT: Duration = Duration::from_secs(3600);
/// Right after joining a channel, Steam names everybody who was there before.
const SETTLE: Duration = Duration::from_secs(1);
const SETTINGS_FILE: &str = "voice.json";
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// What the voice part runs on. Tests bring their own.
struct Parts {
    /// Makes a connection to a voice server. `None`: there is no way to one.
    transport: Option<Arc<dyn Fn() -> Box<dyn Transport> + Send + Sync>>,
    /// Whether there is an Opus library, or what to tell the person.
    codec: fn() -> Result<(), String>,
    sound: Arc<dyn Fn() -> Box<dyn Backend> + Send + Sync>,
    settings: PathBuf,
    /// See [`ALONE_TIMEOUT`].
    alone: Duration,
}

enum Msg {
    /// A new Steam connection.
    Connection(Connection, SteamId),
    Disconnected,
    Op(VoiceOp),
    Notice(Notice),
    /// About one call: ignored if that call is over.
    ForCall(u64, Input),
    /// The key was pressed that mutes and unmutes.
    Key,
    /// The time to be alone in a call is over, if it is still the time with this
    /// number.
    Alone(u64),
    /// Write the settings (dragging a slider changes them many times a second).
    SaveSettings,
    /// From the microphone test with this number.
    Test(u64, TestEvent),
    Shutdown,
}

/// The session's handle on voice chat.
pub struct Voice {
    tx: mpsc::UnboundedSender<Msg>,
    /// Whether a call of somebody else can be taken.
    can_call: bool,
}

impl Voice {
    pub fn spawn(sink: Sink) -> Self {
        Self::with(Parts { transport: None, codec: ::voice::codec::check, sound: Arc::new(|| Box::new(System)), settings: crate::store::config_dir().join(SETTINGS_FILE), alone: ALONE_TIMEOUT }, sink)
    }

    fn with(parts: Parts, sink: Sink) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let can_call = parts.transport.is_some() && (parts.codec)().is_ok();
        sink(Event::Voice(VoiceEvent::Ready(can_call)));
        tokio::spawn(run(parts, rx, tx.clone(), sink));
        Self { tx, can_call }
    }

    /// One that does nothing.
    #[cfg(test)]
    pub fn idle() -> Self {
        Self { tx: mpsc::unbounded_channel().0, can_call: false }
    }

    pub fn set_connection(&self, conn: Connection, me: SteamId) {
        let _ = self.tx.send(Msg::Connection(conn, me));
    }

    pub fn disconnected(&self) {
        let _ = self.tx.send(Msg::Disconnected);
    }

    pub fn op(&self, op: VoiceOp) {
        let _ = self.tx.send(Msg::Op(op));
    }

    /// Take a service notification if it's a voice one. `may_ring` says
    /// whether this person's calls should reach you.
    pub fn route(&self, name: &str, p: &Packet, may_ring: impl Fn(SteamId) -> bool) -> bool {
        let method = name.split('#').next().unwrap_or(name);
        let Some(parsed) = parse(method, p) else { return false };
        match parsed {
            Ok(notices) => {
                for n in notices {
                    if let Notice::CallRequested { from, .. } = &n
                        && !(self.can_call && may_ring(*from))
                    {
                        tracing::debug!("voice: ignoring a call (not a friend, blocked, invisible, busy or without voice chat)");
                        continue;
                    }
                    let _ = self.tx.send(Msg::Notice(n));
                }
            }
            Err(e) => tracing::debug!("voice: bad notification {method}: {e}"),
        }
        true
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// Read a voice notification, or `None` if `method` isn't one.
fn parse(method: &str, p: &Packet) -> Option<Result<Vec<Notice>, net::Error>> {
    let status = |s: &CVoiceChatUserVoiceStatusNotification| Notice::Status {
        voice_chat: s.voice_chatid(),
        user: s.user_steamid(),
        muted: s.user_muted_mic_locally(),
        deaf: s.user_muted_output_locally(),
        no_mic: s.user_has_no_mic_for_session(),
    };
    Some(match method {
        "WebRTCClientNotifications.NotifyWebRTCSessionConnected" => p.body::<CWebRtcWebRtcSessionConnectedNotification>().map(|n| {
            vec![Notice::SessionConnected(Session { ssrc: n.ssrc(), client_ip: n.client_ip(), client_port: n.client_port(), server_ip: n.server_ip(), server_port: n.server_port() })]
        }),
        "WebRTCClientNotifications.NotifyWebRTCUpdateRemoteDescription" => p.body::<CWebRtcWebRtcUpdateRemoteDescriptionNotification>().map(|n| {
            let kind = serde_json::from_str::<serde_json::Value>(n.remote_description()).ok().and_then(|v| v["type"].as_str().map(str::to_string)).unwrap_or_default();
            vec![Notice::Remote { kind, version: n.remote_description_version(), streams: n.ssrcs_to_accountids.iter().map(|m| (m.ssrc(), m.accountid())).collect() }]
        }),
        "VoiceChatClient.NotifyOneOnOneChatRequested" => p.body::<CVoiceChatOneOnOneChatRequestedNotification>().map(|n| vec![Notice::CallRequested { voice_chat: n.voice_chatid(), from: n.steamid_partner() }]),
        "VoiceChatClient.NotifyOneOnOneChatResponse" => p.body::<CVoiceChatOneOnOneChatRequestResponseNotification>().map(|n| vec![Notice::CallResponse { voice_chat: n.voicechat_id(), from: n.steamid_partner(), accepted: n.accepted_request() }]),
        "VoiceChatClient.NotifyUserJoinedVoiceChat" => p.body::<CVoiceChatUserJoinedVoiceChatNotification>().map(|n| vec![Notice::UserJoined { voice_chat: n.voice_chatid(), user: n.user_steamid() }]),
        "VoiceChatClient.NotifyUserLeftVoiceChat" => p.body::<CVoiceChatUserLeftVoiceChatNotification>().map(|n| vec![Notice::UserLeft { voice_chat: n.voice_chatid(), user: n.user_steamid() }]),
        "VoiceChatClient.NotifyUserVoiceStatus" => p.body::<CVoiceChatUserVoiceStatusNotification>().map(|n| vec![status(&n)]),
        "VoiceChatClient.NotifyAllUsersVoiceStatus" => p.body::<CVoiceChatAllMembersStatusNotification>().map(|n| n.users.iter().map(status).collect()),
        "VoiceChatClient.NotifyVoiceChatEnded" => p.body::<CVoiceChatVoiceChatEndedNotification>().map(|n| vec![Notice::Ended { voice_chat: n.voice_chatid() }]),
        "ChatRoomClient.NotifyShouldRejoinChatRoomVoiceChat" => p.body::<CChatRoomNotifyShouldRejoinChatRoomVoiceChatNotification>().map(|n| vec![Notice::Rejoin { group: n.chat_group_id(), room: n.chat_id() }]),
        _ => return None,
    })
}

/// The saved settings, and whether to begin muted: the microphone must not be
/// open only because nobody can read any more that it was not.
fn load_settings(path: &std::path::Path) -> (VoiceSettings, bool) {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Default::default(),
        Err(e) => {
            tracing::warn!("voice: can't read {}: {e}", path.display());
            return (VoiceSettings::default(), true);
        }
    };
    let Ok(serde_json::Value::Object(saved)) = serde_json::from_slice(&text) else {
        let aside = path.with_extension("json.bad");
        tracing::warn!("voice: {} is damaged and goes to {}", path.display(), aside.display());
        if let Err(e) = std::fs::rename(path, &aside) {
            tracing::warn!("voice: can't put it aside: {e}");
        }
        return (VoiceSettings::default(), true);
    };
    // One at a time, so that a value of a later version doesn't cost the others.
    let (mut settings, mut good, mut muted) = (VoiceSettings::default(), serde_json::Map::new(), false);
    for (name, value) in saved {
        let mut more = good.clone();
        more.insert(name.clone(), value);
        match serde_json::from_value(serde_json::Value::Object(more.clone())) {
            Ok(all) => (settings, good) = (all, more),
            Err(e) => {
                tracing::warn!("voice: the setting {name} can't be read: {e}");
                muted |= matches!(name.as_str(), "mode" | "key");
            }
        }
    }
    (settings, muted)
}

fn save_settings(path: &std::path::Path, s: &VoiceSettings) {
    let saved = serde_json::to_vec_pretty(s).map_err(std::io::Error::from).and_then(|b| crate::store::write_private(path, &b));
    if let Err(e) = saved {
        tracing::warn!("voice: can't save settings: {e}");
    }
}

fn config(m: &Machine) -> EngineConfig {
    let s = &m.settings;
    EngineConfig {
        input: s.input.clone(),
        output: s.output.clone(),
        input_gain: s.input_volume,
        output_gain: s.output_volume,
        muted: m.muted(),
        deaf: m.deaf(),
        mode: s.mode,
        key: s.key.as_ref().map(|k| k.name.clone()).filter(|k| ptt::known(k)),
        toggle_sound: s.toggle_sound,
        threshold: s.threshold,
    }
}

/// The microphone test of the settings while it runs.
struct Test {
    tester: MicTester,
    state: MicTest,
    /// The devices it began with: with others it has to begin again.
    devices: (Option<String>, Option<String>),
}

/// Carries out what the [`Machine`] says.
struct Runner {
    parts: Parts,
    conn: Option<Connection>,
    tx: mpsc::UnboundedSender<Msg>,
    sink: Sink,
    /// The connection between making the offer and starting the audio.
    link: Option<Box<dyn Transport>>,
    engine: Option<Engine>,
    key: Option<ptt::CallKey>,
    ring: Option<Ringer>,
    test: Option<Test>,
    /// How many tests there have been, so that a late word of an old one is ignored.
    tests: u64,
    save_pending: bool,
    /// Since when the call is on.
    since: Option<Instant>,
    /// Nobody else is in the call and nothing is said.
    alone: bool,
    /// How many such times there have been.
    times_alone: u64,
}

impl Runner {
    /// Sends right away, so that Steam gets the requests in the order of the
    /// actions. Only the answer takes a task.
    fn request<Req, Resp>(&self, method: &'static str, req: Req, done: impl FnOnce(Result<Resp, net::Error>) + Send + 'static)
    where
        Req: prost::Message + Send + 'static,
        Resp: prost::Message + Default + Send + 'static,
    {
        let Some(conn) = self.conn.clone() else { return done(Err(net::Error::Disconnected)) };
        let mut call = Box::pin(async move { done(conn.call(method, &req).await) });
        // The first poll sends it.
        if (&mut call).now_or_never().is_none() {
            tokio::spawn(call);
        }
    }

    /// Ask Steam something, and hand the answer to the call that asked.
    fn ask<Req, Resp>(&self, generation: u64, method: &'static str, req: Req, done: impl FnOnce(Result<Resp, Refusal>) -> Reply + Send + 'static)
    where
        Req: prost::Message + Send + 'static,
        Resp: prost::Message + Default + Send + 'static,
    {
        let tx = self.tx.clone();
        self.request(method, req, move |r| _ = tx.send(Msg::ForCall(generation, Input::Reply(done(r.map_err(|e| refusal(&e)))))));
    }

    /// Tell Steam something without waiting on the answer.
    fn tell<Req, Resp>(&self, method: &'static str, req: Req)
    where
        Req: prost::Message + Send + 'static,
        Resp: prost::Message + Default + Send + 'static,
    {
        self.request(method, req, move |r: Result<Resp, _>| {
            if let Err(e) = r {
                tracing::debug!("voice: {method} failed: {e}");
            }
        });
    }

    /// The key is followed from the beginning of a call to its end, also while
    /// there is no engine.
    fn follow_key(&mut self, m: &Machine) {
        let key = m.settings.key.as_ref().map(|k| k.name.as_str()).filter(|k| m.has_call() && ptt::known(k));
        if self.key.as_ref().map(ptt::CallKey::name) != key {
            let tx = self.tx.clone();
            self.key = key.map(|k| ptt::CallKey::new(k, (self.parts.sound)().as_ref(), move || _ = tx.send(Msg::Key)));
        }
    }

    fn engine(&self, f: impl FnOnce(&Engine)) {
        if let Some(e) = &self.engine {
            f(e);
        }
    }

    fn start_engine(&mut self, answer: &str, generation: u64, m: &Machine) -> Result<(), String> {
        let mut link = self.link.take().ok_or("no connection to answer")?;
        let answer = Description::from_json(answer).map_err(|e| format!("Couldn't read Steam's answer: {e}"))?;
        link.apply_answer(&answer)?;
        let tx = self.tx.clone();
        let engine = Engine::start(
            link,
            config(m),
            (self.parts.sound)(),
            Box::new(move |e| {
                let _ = tx.send(Msg::ForCall(generation, Input::Engine(e)));
            }),
        );
        engine.set_speakers(answer.ssrcs);
        self.engine = Some(engine);
        Ok(())
    }

    /// Hands something to the call after a while, if it is still on then.
    fn later(&self, generation: u64, after: Duration, input: Input) {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            let _ = tx.send(Msg::ForCall(generation, input));
        });
    }

    /// Follows a call that is on: since when, and whether anybody is there.
    fn watch(&mut self, m: &Machine, state: &VoiceState) {
        let call = state.call.as_ref().filter(|c| c.phase == CallPhase::InCall);
        self.since = call.and(self.since.or_else(|| Some(Instant::now())));
        let alone = call.is_some_and(|c| c.people.iter().all(|p| p.steam_id == m.me() && p.loud == 0));
        if alone != std::mem::replace(&mut self.alone, alone) && alone {
            self.times_alone += 1;
            let (tx, n, time) = (self.tx.clone(), self.times_alone, self.parts.alone);
            tokio::spawn(async move {
                tokio::time::sleep(time).await;
                let _ = tx.send(Msg::Alone(n));
            });
        }
    }

    fn news(&self, news: Vec<News>, m: &Machine) {
        // Also before the call counts as on: the notices overtake the answer
        // that makes it so.
        let arrives = m.in_room() && self.since.is_none_or(|t| t.elapsed() < SETTLE);
        for n in news {
            match n {
                News::Line(friend, line) => {
                    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                    (self.sink)(Event::Voice(VoiceEvent::Line { friend, line, time }));
                }
                News::Sound(_) if arrives => {}
                News::Sound(chime) => {
                    let stream = chime.play((self.parts.sound)().as_ref(), m.settings.output.as_deref());
                    tokio::spawn(async move {
                        // Opening the speakers can take a while.
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        drop(stream);
                    });
                }
            }
        }
    }

    /// As in Steam's client, a new channel is joined at once.
    fn new_room(&self, group: u64) {
        let (tx, sink) = (self.tx.clone(), self.sink.clone());
        let req = CChatRoomCreateChatRoomRequest { chat_group_id: Some(group), name: Some(String::new()), allow_voice: Some(true) };
        self.request("ChatRoom.CreateChatRoom#1", req, move |r: Result<CChatRoomCreateChatRoomResponse, _>| match r {
            Ok(r) => _ = tx.send(Msg::Op(VoiceOp::JoinRoom { group, room: r.chat_room.unwrap_or_default().chat_id() })),
            Err(e) => sink(Event::Voice(VoiceEvent::Problem(e.to_string()))),
        });
    }

    fn mic_test(&mut self, op: MicTestOp, m: &Machine) {
        // In a call the microphone is taken.
        if op == MicTestOp::Record && self.test.is_none() && !m.has_call() {
            self.tests += 1;
            let (tx, n) = (self.tx.clone(), self.tests);
            let tester = MicTester::start(config(m), (self.parts.sound)(), Box::new(move |e| _ = tx.send(Msg::Test(n, e))));
            self.test = Some(Test { tester, state: MicTest::Off, devices: (m.settings.input.clone(), m.settings.output.clone()) });
        }
        if op == MicTestOp::Cancel {
            self.end_test();
        } else if let Some(t) = &self.test {
            t.tester.op(op);
        }
    }

    fn end_test(&mut self) {
        if self.test.take().is_some() {
            (self.sink)(Event::Voice(VoiceEvent::MicTest { state: MicTest::Off, level: 0.0 }));
        }
    }

    fn test_event(&mut self, n: u64, e: TestEvent, m: &mut Machine) {
        let Some(t) = self.test.as_mut().filter(|_| n == self.tests) else { return };
        let level = match e {
            TestEvent::State(MicTest::Off) => return self.end_test(),
            TestEvent::State(state) => {
                t.state = state;
                0.0
            }
            TestEvent::Level(level) => level,
            TestEvent::Muted(muted) => return m.muted_elsewhere(muted),
            TestEvent::Failed(why) => return (self.sink)(Event::Voice(VoiceEvent::Problem(why))),
        };
        (self.sink)(Event::Voice(VoiceEvent::MicTest { state: t.state, level }));
    }

    fn stop_engine(&mut self) {
        self.link = None;
        if let Some(e) = self.engine.take() {
            // Stopping waits for the audio threads.
            tokio::task::spawn_blocking(move || drop(e));
        }
    }

    fn run(&mut self, actions: Vec<Action>, m: &Machine) {
        let g = m.generation();
        for action in actions {
            match action {
                Action::Connect => {
                    self.end_test();
                    let codec = (self.parts.codec)();
                    let Some(transport) = self.parts.transport.as_ref().filter(|_| codec.is_ok()) else {
                        let why = codec.err().unwrap_or_else(|| "Voice chat isn't available in this version.".into());
                        let _ = self.tx.send(Msg::ForCall(g, Input::Broken(why)));
                        continue;
                    };
                    let mut link = transport();
                    let offer = link.offer();
                    self.link = Some(link);
                    self.later(g, CONNECT_TIMEOUT, Input::ConnectTimeout);
                    let req = CWebRtcClientInitiateWebRtcConnectionRequest { sdp: Some(offer), browser_name: Some("Aurora".to_string()), browser_version: Some(env!("CARGO_PKG_VERSION").to_string()) };
                    self.ask(g, "WebRTCClient.InitiateWebRTCConnection#1", req, |r: Result<CWebRtcClientInitiateWebRtcConnectionResponse, Refusal>| Reply::Offer(r.map(|a| a.remote_description().to_string())));
                }
                Action::StartEngine { answer } => {
                    if let Err(e) = self.start_engine(&answer, g, m) {
                        let _ = self.tx.send(Msg::ForCall(g, Input::Broken(e)));
                    }
                }
                Action::StopEngine => self.stop_engine(),
                Action::JoinRoom { group, room } => {
                    let req = CChatRoomJoinVoiceChatRequest { chat_group_id: Some(group), chat_id: Some(room) };
                    self.ask(g, "ChatRoom.JoinVoiceChat#1", req, |r: Result<CChatRoomJoinVoiceChatResponse, Refusal>| Reply::Joined(r.map(|a| a.voice_chatid())));
                }
                Action::LeaveRoom { group, room } => {
                    self.tell::<_, CChatRoomLeaveVoiceChatResponse>("ChatRoom.LeaveVoiceChat#1", CChatRoomLeaveVoiceChatRequest { chat_group_id: Some(group), chat_id: Some(room) });
                }
                Action::RequestCall(friend) => {
                    let req = CVoiceChatRequestOneOnOneChatRequest { steamid_partner: Some(friend) };
                    self.ask(g, "VoiceChat.RequestOneOnOneChat#1", req, |r: Result<CVoiceChatRequestOneOnOneChatResponse, Refusal>| Reply::Requested(r.map(|a| a.voice_chatid())));
                }
                Action::AnswerCall { friend, voice_chat, accept } => {
                    let req = CVoiceChatAnswerOneOnOneChatRequest { voice_chatid: Some(voice_chat), steamid_partner: Some(friend), accepted_request: Some(accept) };
                    if accept {
                        self.ask(g, "VoiceChat.AnswerOneOnOneChat#1", req, |r: Result<CVoiceChatAnswerOneOnOneChatResponse, Refusal>| Reply::Answered(r.map(|_| ())));
                    } else {
                        self.tell::<_, CVoiceChatAnswerOneOnOneChatResponse>("VoiceChat.AnswerOneOnOneChat#1", req);
                    }
                }
                Action::EndCall(friend) => {
                    self.tell::<_, CVoiceChatEndOneOnOneChatResponse>("VoiceChat.EndOneOnOneChat#1", CVoiceChatEndOneOnOneChatRequest { steamid_partner: Some(friend) });
                }
                Action::Report { voice_chat, session: s } => {
                    let req = CVoiceChatUpdateVoiceChatWebRtcDataRequest {
                        voice_chatid: Some(voice_chat),
                        ip_webrtc_server: Some(s.server_ip),
                        port_webrtc_server: Some(s.server_port),
                        ip_webrtc_client: Some(s.client_ip),
                        port_webrtc_client: Some(s.client_port),
                        ssrc_my_sending_stream: Some(s.ssrc),
                        user_agent: Some(concat!("Aurora/", env!("CARGO_PKG_VERSION")).to_string()),
                        has_audio_worklets_support: Some(false),
                        has_webrtc_data_channel: Some(false),
                        accepts_webrtc_video: Some(false),
                        sends_webrtc_video: Some(false),
                    };
                    self.ask(g, "VoiceChat.UpdateVoiceChatWebRTCData#1", req, |r: Result<CVoiceChatUpdateVoiceChatWebRtcDataResponse, Refusal>| Reply::Reported(r.map(|_| ())));
                }
                Action::SendStatus { voice_chat, muted, deaf, no_mic } => {
                    if let Some(conn) = &self.conn {
                        let req = CVoiceChatUserVoiceStatusNotification {
                            voice_chatid: Some(voice_chat),
                            user_steamid: Some(m.me()),
                            user_muted_mic_locally: Some(muted),
                            user_muted_output_locally: Some(deaf),
                            user_has_no_mic_for_session: Some(no_mic),
                            user_webaudio_sample_rate: Some(::voice::codec::SAMPLE_RATE as i32),
                            user_sends_video: Some(false),
                        };
                        if let Err(e) = conn.notify_service("VoiceChat.NotifyUserVoiceStatus#1", &req) {
                            tracing::debug!("voice: status not sent: {e}");
                        }
                    }
                }
                Action::Acknowledge { version, session: s } => {
                    let req = CWebRtcClientAcknowledgeUpdatedRemoteDescriptionRequest {
                        ip_webrtc_server: Some(s.server_ip),
                        port_webrtc_server: Some(s.server_port),
                        ip_webrtc_session_client: Some(s.client_ip),
                        port_webrtc_session_client: Some(s.client_port),
                        remote_description_version: Some(version),
                    };
                    self.tell::<_, CWebRtcClientAcknowledgeUpdatedRemoteDescriptionResponse>("WebRTCClient.AcknowledgeUpdatedRemoteDescription#1", req);
                }
                Action::Transmit(on) => self.engine(|e| e.set_transmit(on)),
                Action::Mute(on) => self.engine(|e| e.set_muted(on)),
                Action::Deaf(on) => self.engine(|e| e.set_deaf(on)),
                Action::Speakers(list) => self.engine(|e| e.set_speakers(list)),
                Action::PersonGain(ssrc, gain) => self.engine(|e| e.set_person_gain(ssrc, gain)),
                Action::Tune => {
                    self.engine(|e| e.tune(config(m)));
                    if self.test.as_ref().is_some_and(|t| t.devices != (m.settings.input.clone(), m.settings.output.clone())) {
                        self.end_test();
                    }
                }
                Action::RetryIn(time) => self.later(g, time, Input::Retry),
                Action::Ring(on) => self.ring = on.then(|| Ringer::start((self.parts.sound)().as_ref(), m.settings.output.as_deref())),
                Action::RingTimer => self.later(g, RING_TIMEOUT, Input::RingTimeout),
                Action::SaveSettings => {
                    (self.sink)(Event::Voice(VoiceEvent::Settings(m.settings.clone())));
                    if !std::mem::replace(&mut self.save_pending, true) {
                        let tx = self.tx.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(SAVE_DELAY).await;
                            let _ = tx.send(Msg::SaveSettings);
                        });
                    }
                }
                Action::Ended(why) => (self.sink)(Event::Voice(VoiceEvent::Ended(why))),
            }
        }
    }
}

/// Fail says nothing about the reason, as in Steam's client. Any other result
/// is Steam's last word.
fn refusal(e: &net::Error) -> Refusal {
    Refusal { why: e.to_string(), maybe_later: !matches!(e, net::Error::EResult(code, _) if *code != net::eresult::FAIL) }
}

async fn run(parts: Parts, mut rx: mpsc::UnboundedReceiver<Msg>, tx: mpsc::UnboundedSender<Msg>, sink: Sink) {
    let (settings, muted) = load_settings(&parts.settings);
    sink(Event::Voice(VoiceEvent::Settings(settings.clone())));
    let mut machine = Machine::new(0, settings);
    machine.muted_elsewhere(muted);
    let mut runner = Runner { parts, conn: None, tx, sink: sink.clone(), link: None, engine: None, key: None, ring: None, test: None, tests: 0, save_pending: false, since: None, alone: false, times_alone: 0 };
    let mut shown = VoiceState::default();
    while let Some(msg) = rx.recv().await {
        let input = match msg {
            Msg::Connection(conn, me) => {
                runner.conn = Some(conn);
                machine.set_me(me);
                continue;
            }
            Msg::Op(VoiceOp::ListDevices) => {
                let sink = sink.clone();
                tokio::task::spawn_blocking(move || {
                    let ::voice::audio::Devices { inputs, outputs } = ::voice::audio::devices();
                    sink(Event::Voice(VoiceEvent::Devices { inputs, outputs }));
                });
                continue;
            }
            Msg::Op(VoiceOp::MicTest(op)) => {
                runner.mic_test(op, &machine);
                continue;
            }
            Msg::Op(VoiceOp::NewRoom { group }) => {
                runner.new_room(group);
                continue;
            }
            Msg::Test(n, e) => {
                runner.test_event(n, e, &mut machine);
                continue;
            }
            Msg::Op(op) => Input::Op(op),
            // While there is an engine, it does that itself.
            Msg::Key if runner.engine.is_none() && machine.has_call() && machine.settings.mode == TalkMode::Open => Input::Op(VoiceOp::SetMuted(!machine.muted())),
            Msg::Key => continue,
            Msg::Alone(n) if runner.alone && n == runner.times_alone => Input::Idle,
            Msg::Alone(_) => continue,
            Msg::Notice(n) => Input::Notice(n),
            Msg::ForCall(generation, input) => {
                if generation != machine.generation() {
                    continue;
                }
                input
            }
            Msg::Disconnected => {
                runner.conn = None;
                Input::Disconnected
            }
            Msg::SaveSettings => {
                runner.save_pending = false;
                save_settings(&runner.parts.settings, &machine.settings);
                continue;
            }
            Msg::Shutdown => {
                if runner.save_pending {
                    save_settings(&runner.parts.settings, &machine.settings);
                }
                runner.end_test();
                runner.conn = None;
                let actions = machine.handle(Input::Disconnected);
                runner.run(actions, &machine);
                sink(Event::Voice(VoiceEvent::State(VoiceState::default())));
                return;
            }
        };
        let actions = machine.handle(input);
        runner.run(actions, &machine);
        runner.follow_key(&machine);
        if let Some(t) = &runner.test {
            t.tester.tune(config(&machine));
        }
        let state = machine.state();
        runner.news(machine.take_news(), &machine);
        runner.watch(&machine, &state);
        if state != shown {
            shown = state.clone();
            sink(Event::Voice(VoiceEvent::State(state)));
        }
    }
}
