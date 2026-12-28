//! Whole voice parts talking to each other, with an invented Steam and an
//! invented voice server between them. Nothing leaves this process.

use super::*;
use ::voice::testing::{Exchange, FakeSound};
use model::account_to_steam_id as person;
use model::voice::{CallEnd, CallLine, CallPhase, CallTarget, Participant};
use net::emsg;
use prost::Message;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::Instant;

/// One person's Aurora.
struct User {
    me: SteamId,
    voice: Voice,
    conn: Connection,
    sound: FakeSound,
    events: Arc<Mutex<Vec<VoiceEvent>>>,
    dir: tempfile::TempDir,
}

#[derive(Default)]
struct Rooms {
    /// The stream number of each person's connection.
    streams: HashMap<SteamId, u32>,
    /// Who is in each voice chat.
    members: BTreeMap<u64, Vec<SteamId>>,
    /// The two people of each private call. There is one number for the two at a
    /// time: ending a call names only the other person.
    calls: BTreeMap<u64, [SteamId; 2]>,
    /// What each person asked for.
    asked: Vec<(SteamId, String)>,
    /// Results that Steam gives to the next requests for a method.
    refuse: HashMap<&'static str, Vec<i32>>,
    /// How many updates of a voice server were confirmed.
    confirmed: usize,
}

/// Steam and its voice server.
struct Steam {
    server: Exchange,
    users: Mutex<Vec<Arc<User>>>,
    rooms: Mutex<Rooms>,
}

const ROOM: VoiceOp = VoiceOp::JoinRoom { group: 5, room: 60 };

impl Steam {
    fn new() -> Arc<Self> {
        Arc::new(Self { server: Exchange::default(), users: Default::default(), rooms: Default::default() })
    }

    /// Signs somebody in whose microphone hears a tone.
    fn sign_in(self: &Arc<Self>, account: u32, hz: f32) -> Arc<User> {
        self.sign_in_for(account, hz, ALONE_TIMEOUT)
    }

    /// The same for somebody who may be alone in a call for this long.
    fn sign_in_for(self: &Arc<Self>, account: u32, hz: f32, alone: Duration) -> Arc<User> {
        let (conn, mut sent) = Connection::loopback();
        let me = person(account);
        conn.set_session(me, 1);
        let (server, sound) = (self.server.clone(), FakeSound::new(hz));
        let speakers = sound.clone();
        let dir = tempfile::tempdir().unwrap();
        let parts = Parts { transport: Some(Arc::new(move || server.connect())), codec: ::voice::codec::check, sound: Arc::new(move || Box::new(speakers.clone())), settings: dir.path().join("voice.json"), alone };
        let events: Arc<Mutex<Vec<VoiceEvent>>> = Default::default();
        let log = events.clone();
        let sink: Sink = Arc::new(move |e| if let Event::Voice(e) = e { log.lock().unwrap().push(e) });
        let user = Arc::new(User { me, voice: Voice::with(parts, sink), conn: conn.clone(), sound, events, dir });
        user.voice.set_connection(conn, me);
        self.users.lock().unwrap().push(user.clone());
        let steam = self.clone();
        tokio::spawn(async move {
            while let Some(bytes) = sent.recv().await {
                let p = Packet::decode(&bytes).unwrap().unwrap();
                steam.answer(me, &p);
            }
        });
        user
    }

    fn user(&self, id: SteamId) -> Arc<User> {
        self.users.lock().unwrap().iter().find(|u| u.me == id).unwrap().clone()
    }

    fn tell(&self, to: SteamId, method: &str, body: &impl Message) {
        let p = Packet { emsg: emsg::SERVICE_METHOD, header: Default::default(), body: body.encode_to_vec() };
        assert!(self.user(to).voice.route(&format!("{method}#1"), &p, |_| true), "{method}");
    }

    fn answer(&self, from: SteamId, p: &Packet) {
        let method = p.header.target_job_name().trim_end_matches("#1").to_string();
        self.rooms.lock().unwrap().asked.push((from, method.clone()));
        let refused = self.rooms.lock().unwrap().refuse.iter_mut().find(|r| *r.0 == method).and_then(|r| r.1.pop());
        // The answer first, then what Steam tells of its own accord.
        let mut then: Box<dyn FnOnce()> = Box::new(|| {});
        let body = match method.as_str() {
            _ if refused.is_some() => Vec::new(),
            "WebRTCClient.InitiateWebRTCConnection" => {
                let r: CWebRtcClientInitiateWebRtcConnectionRequest = p.body().unwrap();
                assert_eq!(r.browser_name(), "Aurora", "it says who it is");
                let (answer, ssrc) = self.server.answer(r.sdp(), &[]);
                self.rooms.lock().unwrap().streams.insert(from, ssrc);
                then = Box::new(move || self.tell(from, "WebRTCClientNotifications.NotifyWebRTCSessionConnected", &CWebRtcWebRtcSessionConnectedNotification { ssrc: Some(ssrc), client_ip: Some(1), client_port: Some(2), server_ip: Some(3), server_port: Some(4) }));
                CWebRtcClientInitiateWebRtcConnectionResponse { remote_description: Some(answer) }.encode_to_vec()
            }
            "ChatRoom.CreateChatRoom" => {
                let r: CChatRoomCreateChatRoomRequest = p.body().unwrap();
                assert!(r.allow_voice() && r.name().is_empty());
                CChatRoomCreateChatRoomResponse { chat_room: Some(proto::CChatRoomState { chat_id: Some(61), ..Default::default() }) }.encode_to_vec()
            }
            "ChatRoom.JoinVoiceChat" => {
                let r: CChatRoomJoinVoiceChatRequest = p.body().unwrap();
                CChatRoomJoinVoiceChatResponse { voice_chatid: Some(r.chat_id()) }.encode_to_vec()
            }
            "ChatRoom.LeaveVoiceChat" => {
                let r: CChatRoomLeaveVoiceChatRequest = p.body().unwrap();
                then = Box::new(move || self.leave(from, r.chat_id()));
                Vec::new()
            }
            "VoiceChat.RequestOneOnOneChat" => {
                let to = p.body::<CVoiceChatRequestOneOnOneChatRequest>().unwrap().steamid_partner();
                let mut rooms = self.rooms.lock().unwrap();
                let there = rooms.calls.iter().find(|(_, two)| two.contains(&from) && two.contains(&to)).map(|(id, _)| *id);
                let id = there.unwrap_or(700 + rooms.asked.len() as u64);
                rooms.calls.insert(id, [from, to]);
                then = Box::new(move || self.tell(to, "VoiceChatClient.NotifyOneOnOneChatRequested", &CVoiceChatOneOnOneChatRequestedNotification { voice_chatid: Some(id), steamid_partner: Some(from) }));
                CVoiceChatRequestOneOnOneChatResponse { voice_chatid: Some(id) }.encode_to_vec()
            }
            "VoiceChat.AnswerOneOnOneChat" => {
                let r: CVoiceChatAnswerOneOnOneChatRequest = p.body().unwrap();
                let told = CVoiceChatOneOnOneChatRequestResponseNotification { voicechat_id: r.voice_chatid, steamid_partner: Some(from), accepted_request: r.accepted_request };
                then = Box::new(move || self.tell(r.steamid_partner(), "VoiceChatClient.NotifyOneOnOneChatResponse", &told));
                Vec::new()
            }
            "VoiceChat.EndOneOnOneChat" => {
                let other = p.body::<CVoiceChatEndOneOnOneChatRequest>().unwrap().steamid_partner();
                let mut rooms = self.rooms.lock().unwrap();
                let ended: Vec<u64> = rooms.calls.iter().filter(|(_, two)| two.contains(&from) && two.contains(&other)).map(|(id, _)| *id).collect();
                ended.iter().for_each(|id| _ = (rooms.members.remove(id), rooms.calls.remove(id)));
                then = Box::new(move || ended.iter().for_each(|id| self.tell(other, "VoiceChatClient.NotifyVoiceChatEnded", &CVoiceChatVoiceChatEndedNotification { voice_chatid: Some(*id), ..Default::default() })));
                Vec::new()
            }
            "VoiceChat.UpdateVoiceChatWebRTCData" => {
                let r: CVoiceChatUpdateVoiceChatWebRtcDataRequest = p.body().unwrap();
                assert_eq!(Some(&r.ssrc_my_sending_stream()), self.rooms.lock().unwrap().streams.get(&from), "the connection is the one that Steam saw");
                then = Box::new(move || self.join(from, r.voice_chatid()));
                Vec::new()
            }
            "VoiceChat.NotifyUserVoiceStatus" => {
                let s: CVoiceChatUserVoiceStatusNotification = p.body().unwrap();
                let others = self.rooms.lock().unwrap().members.get(&s.voice_chatid()).cloned().unwrap_or_default();
                others.into_iter().filter(|o| *o != from).for_each(|o| self.tell(o, "VoiceChatClient.NotifyUserVoiceStatus", &s));
                return; // nobody waits for an answer
            }
            "WebRTCClient.AcknowledgeUpdatedRemoteDescription" => {
                self.rooms.lock().unwrap().confirmed += 1;
                Vec::new()
            }
            other => panic!("nobody taught Steam {other}"),
        };
        let header = proto::CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(refused.unwrap_or(1)), ..Default::default() };
        self.user(from).conn.receive(Packet { emsg: emsg::SERVICE_METHOD_RESPONSE, header, body });
        then();
    }

    fn join(&self, who: SteamId, chat: u64) {
        let mut rooms = self.rooms.lock().unwrap();
        let members = rooms.members.entry(chat).or_default();
        let new = !members.contains(&who);
        if new {
            members.push(who);
        }
        let members = members.clone();
        drop(rooms);
        for (a, b) in members.iter().filter(|m| new && **m != who).flat_map(|m| [(*m, who), (who, *m)]) {
            self.tell(a, "VoiceChatClient.NotifyUserJoinedVoiceChat", &CVoiceChatUserJoinedVoiceChatNotification { voice_chatid: Some(chat), user_steamid: Some(b), ..Default::default() });
        }
        self.streams_changed(chat);
    }

    fn leave(&self, who: SteamId, chat: u64) {
        let rest = {
            let mut rooms = self.rooms.lock().unwrap();
            let members = rooms.members.entry(chat).or_default();
            members.retain(|m| *m != who);
            members.clone()
        };
        rest.iter().for_each(|m| self.tell(*m, "VoiceChatClient.NotifyUserLeftVoiceChat", &CVoiceChatUserLeftVoiceChatNotification { voice_chatid: Some(chat), user_steamid: Some(who), ..Default::default() }));
        self.streams_changed(chat);
    }

    /// Tells everybody in a chat who is on which stream.
    fn streams_changed(&self, chat: u64) {
        let streams: Vec<(SteamId, u32)> = {
            let rooms = self.rooms.lock().unwrap();
            rooms.members.get(&chat).into_iter().flatten().map(|m| (*m, rooms.streams[m])).collect()
        };
        self.server.group(&streams.iter().map(|s| s.1).collect::<Vec<_>>());
        for (to, _) in &streams {
            let mapping = |(id, ssrc): &(SteamId, u32)| CWebRtcWebRtcUpdateRemoteDescriptionNotificationCssrcToAccountIdMapping { ssrc: Some(*ssrc), accountid: Some(model::steam_id_to_account(*id)) };
            let told = CWebRtcWebRtcUpdateRemoteDescriptionNotification {
                remote_description: Some(r#"{"type":"offer","sdp":""}"#.into()),
                remote_description_version: Some(1),
                ssrcs_to_accountids: streams.iter().filter(|s| s.0 != *to).map(mapping).collect(),
            };
            self.tell(*to, "WebRTCClientNotifications.NotifyWebRTCUpdateRemoteDescription", &told);
        }
    }

    fn asked(&self, who: &User, method: &str) -> usize {
        self.rooms.lock().unwrap().asked.iter().filter(|(id, m)| *id == who.me && m == method).count()
    }

    /// Cuts somebody's connection to the voice server. As many new ones fail
    /// after it.
    fn cut(&self, who: &User, failures: usize) {
        let mut rooms = self.rooms.lock().unwrap();
        rooms.refuse.insert("WebRTCClient.InitiateWebRTCConnection", vec![2; failures]);
        self.server.cut(rooms.streams[&who.me]);
    }
}

/// Lets other tasks run while something blocks this one.
fn wait(done: impl Fn() -> bool, what: &str) {
    tokio::task::block_in_place(|| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "waited for: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

impl User {
    fn state(&self) -> VoiceState {
        self.events.lock().unwrap().iter().rev().find_map(|e| if let VoiceEvent::State(s) = e { Some(s.clone()) } else { None }).unwrap_or_default()
    }

    fn phase(&self) -> Option<CallPhase> {
        self.state().call.map(|c| c.phase)
    }

    fn in_call(&self) -> bool {
        self.phase() == Some(CallPhase::InCall)
    }

    fn sees(&self, who: &User) -> Option<Participant> {
        self.state().call?.people.into_iter().find(|p| p.steam_id == who.me)
    }

    fn ended(&self) -> Option<CallEnd> {
        self.events.lock().unwrap().iter().rev().find_map(|e| if let VoiceEvent::Ended(why) = e { Some(why.clone()) } else { None })
    }

    fn settings(&self) -> VoiceSettings {
        wait(|| self.events.lock().unwrap().iter().any(|e| matches!(e, VoiceEvent::Settings(_))), "the settings");
        self.events.lock().unwrap().iter().rev().find_map(|e| if let VoiceEvent::Settings(s) = e { Some(s.clone()) } else { None }).unwrap()
    }

    fn hears(&self, hz: f32) -> bool {
        tokio::task::block_in_place(|| self.sound.plays(hz))
    }

    fn hears_nothing(&self) -> bool {
        tokio::task::block_in_place(|| {
            std::thread::sleep(Duration::from_millis(400)); // what is on its way
            self.sound.stays_silent(Duration::from_millis(400))
        })
    }
}

/// Two people in a call.
fn call(steam: &Arc<Steam>) -> (Arc<User>, Arc<User>) {
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    a.voice.op(VoiceOp::CallFriend(b.me));
    wait(|| b.state().incoming == [a.me], "the call");
    b.voice.op(VoiceOp::Accept(a.me));
    wait(|| a.in_call() && b.in_call(), "both in the call");
    (a, b)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_rings_is_picked_up_and_carries_both_voices() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    a.voice.op(VoiceOp::CallFriend(b.me));
    wait(|| b.state().incoming == [a.me] && a.phase() == Some(CallPhase::Ringing), "the call");
    wait(|| [&a, &b].iter().all(|u| u.sound.heard().iter().any(|s| s.abs() > 0.02)), "it rings on both sides");
    assert_eq!(steam.server.arrived(1001), 0, "nobody is heard while it rings");
    b.voice.op(VoiceOp::Accept(a.me));
    wait(|| a.in_call() && b.in_call(), "both in the call");
    assert!(a.hears(1000.0) && b.hears(440.0));
    wait(|| a.sees(&b).is_some_and(|p| p.loud > 20) && b.sees(&a).is_some_and(|p| p.loud > 20), "who talks");
    assert_eq!(a.state().call.unwrap().target, CallTarget::Friend(b.me));
    assert!(steam.rooms.lock().unwrap().confirmed >= 2);

    b.voice.op(VoiceOp::Leave);
    wait(|| a.state() == VoiceState::default() && b.state() == VoiceState::default(), "both out of it");
    assert_eq!((a.ended(), b.ended()), (Some(CallEnd::Finished), Some(CallEnd::Finished)));
    assert_eq!((steam.asked(&a, "VoiceChat.EndOneOnOneChat"), steam.asked(&b, "VoiceChat.EndOneOnOneChat")), (0, 1), "one of them tells Steam");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_can_be_declined_or_taken_back() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    a.voice.op(VoiceOp::CallFriend(b.me));
    wait(|| b.state().incoming == [a.me], "the call");
    b.voice.op(VoiceOp::Decline(a.me));
    wait(|| a.ended() == Some(CallEnd::Declined) && (a.state(), b.state()) == Default::default(), "the answer");

    a.voice.op(VoiceOp::CallFriend(b.me));
    wait(|| b.state().incoming == [a.me], "the second call");
    a.voice.op(VoiceOp::Leave);
    wait(|| b.state().incoming.is_empty(), "it stops ringing");
    assert_eq!(b.ended(), None, "there was no call to end");
}

#[tokio::test(flavor = "multi_thread")]
async fn three_people_in_a_channel_hear_each_other() {
    let steam = Steam::new();
    let all = [steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0), steam.sign_in(3, 700.0)];
    let [a, b, c] = &all;
    all.iter().for_each(|u| u.voice.op(ROOM));
    wait(|| all.iter().all(|u| u.in_call() && u.state().call.unwrap().people.len() == 3), "three people");
    // Each voice on its own, by turning the other one down.
    c.voice.op(VoiceOp::SetPersonVolume(a.me, 0.0));
    assert!(c.hears(1000.0));
    c.voice.op(VoiceOp::SetPersonVolume(a.me, 1.0));
    c.voice.op(VoiceOp::SetPersonVolume(b.me, 0.0));
    assert!(c.hears(440.0));

    b.voice.op(VoiceOp::SetMuted(true));
    wait(|| [a, c].iter().all(|u| u.sees(b).is_some_and(|p| p.muted)), "the others see it");
    assert!(a.hears(700.0), "only the third one is left");

    c.voice.op(VoiceOp::Leave);
    wait(|| a.sees(c).is_none() && b.sees(c).is_none(), "one of them has left");
    assert!(a.hears_nothing());
    assert!(b.hears(440.0));
    // Kept for the next call and the next start.
    let saved = || std::fs::read(c.dir.path().join("voice.json")).ok().and_then(|s| serde_json::from_slice::<VoiceSettings>(&s).ok());
    wait(|| saved().is_some_and(|s| s.volume_of(b.me) == 0.0 && s.volume_of(a.me) == 1.0), "the saved volumes");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_that_steam_moves_is_joined_again() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    [&a, &b].iter().for_each(|u| u.voice.op(ROOM));
    wait(|| a.sees(&b).is_some() && b.sees(&a).is_some(), "both in the channel");
    for u in [&a, &b] {
        steam.tell(u.me, "ChatRoomClient.NotifyShouldRejoinChatRoomVoiceChat", &CChatRoomNotifyShouldRejoinChatRoomVoiceChatNotification { chat_group_id: Some(5), chat_id: Some(60) });
    }
    wait(|| [&a, &b].iter().all(|u| steam.asked(u, "ChatRoom.JoinVoiceChat") == 2 && u.in_call()), "the second time");
    assert!(a.hears(1000.0) && b.hears(440.0));
    assert_eq!(a.ended(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_packets_do_not_end_the_sound() {
    let steam = Steam::new();
    // One in six, sometimes two in a row.
    steam.server.lose(|_, seq| matches!(seq % 12, 3 | 4));
    let (a, b) = call(&steam);
    assert!(a.hears(1000.0) && b.hears(440.0));
    assert!(a.in_call() && b.in_call());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_connection_comes_back_without_ringing() {
    let steam = Steam::new();
    let (a, b) = call(&steam);
    assert!(b.hears(440.0));
    steam.cut(&a, 1);
    wait(|| a.phase() == Some(CallPhase::Connecting), "the failure");
    assert!(b.in_call() && b.sees(&a).is_some());
    wait(|| a.in_call(), "the second attempt");
    assert!(a.hears(1000.0) && b.hears(440.0));
    assert_eq!((steam.asked(&a, "VoiceChat.RequestOneOnOneChat"), steam.asked(&a, "WebRTCClient.InitiateWebRTCConnection")), (1, 3));
    assert_eq!((a.ended(), b.ended()), (None, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_who_call_each_other_at_once_are_in_one_call() {
    for _ in 0..5 {
        let steam = Steam::new();
        let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
        a.voice.op(VoiceOp::CallFriend(b.me));
        b.voice.op(VoiceOp::CallFriend(a.me));
        wait(|| a.in_call() && b.in_call() && a.sees(&b).is_some() && b.sees(&a).is_some(), "the call");
        assert!(a.hears(1000.0) && b.hears(440.0));
        assert_eq!((a.ended(), b.ended()), (None, None));
        assert_eq!(steam.asked(&a, "VoiceChat.EndOneOnOneChat") + steam.asked(&b, "VoiceChat.EndOneOnOneChat"), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn steam_gets_the_requests_in_their_order() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    for round in 1..=10 {
        a.voice.op(ROOM);
        wait(|| a.in_call(), "in the channel");
        b.voice.op(VoiceOp::CallFriend(a.me));
        wait(|| a.state().incoming == [b.me], "the call");
        steam.rooms.lock().unwrap().asked.clear();
        a.voice.op(VoiceOp::Accept(b.me));
        wait(|| steam.asked(&a, "VoiceChat.AnswerOneOnOneChat") == 1, "the answer");
        let first = steam.rooms.lock().unwrap().asked.iter().find(|r| r.0 == a.me).unwrap().1.clone();
        assert_eq!(first, "ChatRoom.LeaveVoiceChat", "round {round}");
        a.voice.op(VoiceOp::Leave);
        wait(|| b.state() == VoiceState::default(), "the end");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hanging_up_while_it_connects_again_stops_the_ringing() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    a.voice.op(VoiceOp::CallFriend(b.me));
    wait(|| b.state().incoming == [a.me] && a.phase() == Some(CallPhase::Ringing), "the call");
    steam.cut(&a, 5);
    wait(|| a.phase() == Some(CallPhase::Connecting), "the failure");
    a.voice.op(VoiceOp::Leave);
    wait(|| b.state().incoming.is_empty(), "it stops ringing");

    // The same in a channel.
    steam.rooms.lock().unwrap().refuse.clear();
    [&a, &b].iter().for_each(|u| u.voice.op(ROOM));
    wait(|| a.sees(&b).is_some() && b.sees(&a).is_some(), "both in the channel");
    steam.cut(&a, 5);
    wait(|| a.phase() == Some(CallPhase::Connecting), "the failure");
    a.voice.op(VoiceOp::Leave);
    wait(|| b.sees(&a).is_none(), "a has left");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_friend_can_answer_while_the_caller_connects_again() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    let ring_and_cut = || {
        a.voice.op(VoiceOp::CallFriend(b.me));
        wait(|| b.state().incoming == [a.me] && a.phase() == Some(CallPhase::Ringing), "the call");
        steam.cut(&a, 1);
        wait(|| a.phase() == Some(CallPhase::Connecting), "the failure");
    };
    ring_and_cut();
    b.voice.op(VoiceOp::Decline(a.me));
    wait(|| a.ended() == Some(CallEnd::Declined) && a.state() == VoiceState::default(), "the answer");

    ring_and_cut();
    b.voice.op(VoiceOp::Accept(a.me));
    wait(|| a.in_call() && b.in_call(), "both in the call");
    assert!(a.hears(1000.0) && b.hears(440.0));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_mutes_while_the_call_connects_again() {
    let steam = Steam::new();
    let (a, b) = call(&steam);
    a.voice.op(VoiceOp::SetSettings(VoiceSettings { key: Some(model::voice::TalkKey { name: "F18".into(), label: "F18".into() }), ..a.settings() }));
    assert!(b.hears(440.0));
    steam.cut(&a, 2);
    wait(|| a.phase() == Some(CallPhase::Connecting), "the failure");
    ptt::window_key("F18", true);
    ptt::window_key("F18", false);
    wait(|| a.state().call.is_some_and(|c| c.muted), "it shows at once");
    wait(|| a.in_call() && b.sees(&a).is_some_and(|p| p.muted), "back in the call");
    assert!(b.hears_nothing());
    ptt::window_key("F18", true);
    ptt::window_key("F18", false);
    assert!(b.hears(440.0), "the engine has the key again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_microphone_that_is_plugged_in_during_a_call_is_used() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    a.sound.remove_microphone(None);
    b.voice.op(ROOM);
    wait(|| b.in_call(), "one in the channel");
    a.voice.op(ROOM);
    wait(|| b.sees(&a).is_some_and(|p| p.no_mic) && a.state().call.unwrap().mic_problem.is_some(), "no microphone");
    a.sound.add_microphone(None, 440.0);
    assert!(b.hears(440.0));
    wait(|| b.sees(&a).is_some_and(|p| !p.no_mic) && a.state().call.unwrap().mic_problem.is_none(), "it works");
}

#[test]
fn damaged_settings_never_open_the_microphone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("voice.json");
    let load = |text: &str| {
        std::fs::write(&path, text).unwrap();
        load_settings(&path)
    };
    assert_eq!(load_settings(&path), Default::default(), "a new one");

    let (s, muted) = load(r#"{"mode":"PushToTalk","key":{"name":"F9","label":"F9"},"threshold":"Loud","people":{"7":0.5},"new":1}"#);
    assert_eq!((s.mode, s.threshold, s.volume_of(7), muted), (TalkMode::PushToTalk, Default::default(), 0.5, false), "one value of a later version");
    assert_eq!(s.key.unwrap().name, "F9");
    let (s, muted) = load(r#"{"mode":"Whisper","input_volume":0.5}"#);
    assert_eq!((s.mode, s.input_volume, muted), (TalkMode::Open, 0.5, true));

    let half = r#"{"mode":"PushToTalk","key":{"name":"F9","la"#;
    assert_eq!(load(half), (VoiceSettings::default(), true));
    assert_eq!(std::fs::read_to_string(dir.path().join("voice.json.bad")).unwrap(), half);
    assert!(!path.exists());

    let s = VoiceSettings { mode: TalkMode::PushToMute, input: Some("headset".into()), ..Default::default() };
    save_settings(&path, &s);
    assert_eq!(load_settings(&path), (s, false));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_of_steam_is_tried_again_and_a_refusal_is_not() {
    let steam = Steam::new();
    let a = steam.sign_in(1, 440.0);
    steam.rooms.lock().unwrap().refuse.insert("WebRTCClient.InitiateWebRTCConnection", vec![15]);
    steam.rooms.lock().unwrap().refuse.insert("ChatRoom.JoinVoiceChat", vec![2]);
    a.voice.op(ROOM);
    wait(|| a.in_call(), "the third attempt");
    assert_eq!((steam.asked(&a, "WebRTCClient.InitiateWebRTCConnection"), steam.asked(&a, "ChatRoom.JoinVoiceChat")), (3, 2));
    a.voice.op(VoiceOp::Leave);
    wait(|| a.ended() == Some(CallEnd::Finished), "the end");

    steam.rooms.lock().unwrap().refuse.insert("ChatRoom.JoinVoiceChat", vec![15]);
    a.voice.op(ROOM);
    wait(|| matches!(a.ended(), Some(CallEnd::Failed(_))), "the refusal");
    assert_eq!(a.state(), VoiceState::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn another_microphone_and_the_key_during_a_call() {
    let steam = Steam::new();
    let (a, b) = call(&steam);
    a.sound.add_microphone(Some("headset"), 700.0);
    assert!(b.hears(440.0));
    let mut s = VoiceSettings { input: Some("headset".into()), output: Some("headset".into()), ..a.settings() };
    a.voice.op(VoiceOp::SetSettings(s.clone()));
    assert!(b.hears(700.0));
    wait(|| a.sound.output().as_deref() == Some("headset"), "the other speakers");

    // The key mutes, and the friend sees it.
    s.key = Some(model::voice::TalkKey { name: "F23".into(), label: "F23".into() });
    a.voice.op(VoiceOp::SetSettings(s));
    wait(
        || {
            ptt::window_key("F23", true);
            ptt::window_key("F23", false);
            b.sees(&a).is_some_and(|p| p.muted)
        },
        "muted by the key",
    );
    assert!(a.state().call.unwrap().muted);
    assert!(b.hears_nothing());
}

#[tokio::test(flavor = "multi_thread")]
async fn losing_steam_ends_the_call() {
    let steam = Steam::new();
    let (a, _b) = call(&steam);
    a.voice.disconnected();
    wait(|| a.ended() == Some(CallEnd::Failed("The connection to Steam was lost".into())), "the end");
    assert_eq!(steam.asked(&a, "VoiceChat.EndOneOnOneChat"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_microphone_test_ends_when_a_call_begins() {
    let steam = Steam::new();
    let (a, b) = (steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0));
    let test = |u: &User| u.events.lock().unwrap().iter().rev().find_map(|e| if let VoiceEvent::MicTest { state, .. } = e { Some(*state) } else { None }).unwrap_or_default();
    let loudest = |u: &User| u.events.lock().unwrap().iter().fold(0f32, |most, e| if let VoiceEvent::MicTest { level, .. } = e { most.max(*level) } else { most });
    a.voice.op(VoiceOp::MicTest(MicTestOp::Record));
    wait(|| test(&a) == MicTest::Recording && loudest(&a) > 0.2, "the level");
    tokio::time::sleep(Duration::from_secs(1)).await;
    a.voice.op(VoiceOp::MicTest(MicTestOp::StopRecording));
    wait(|| test(&a) == MicTest::Recorded, "the recording");
    a.voice.op(VoiceOp::MicTest(MicTestOp::Play));
    assert!(a.hears(440.0));

    b.voice.op(VoiceOp::CallFriend(a.me));
    wait(|| a.state().incoming == [b.me], "the call");
    a.voice.op(VoiceOp::Accept(b.me));
    wait(|| a.in_call() && b.in_call(), "the call");
    assert_eq!(test(&a), MicTest::Off);
    a.voice.op(VoiceOp::MicTest(MicTestOp::Record));
    assert!(b.hears(440.0));
    assert_eq!(test(&a), MicTest::Off, "the call has the microphone");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_voice_server_or_opus_nothing_rings() {
    let server = Exchange::default();
    let (none, some): (Option<Arc<dyn Fn() -> Box<dyn Transport> + Send + Sync>>, _) = (None, Arc::new(move || server.connect()));
    let no_opus: fn() -> Result<(), String> = || Err("no Opus".into());
    for (transport, codec) in [(none, ::voice::codec::check as fn() -> _), (Some(some), no_opus)] {
        let events: Arc<Mutex<Vec<VoiceEvent>>> = Default::default();
        let log = events.clone();
        let sink: Sink = Arc::new(move |e| if let Event::Voice(e) = e { log.lock().unwrap().push(e) });
        let dir = tempfile::tempdir().unwrap();
        let sound = FakeSound::new(440.0);
        let speakers = sound.clone();
        let voice = Voice::with(Parts { transport, codec, sound: Arc::new(move || Box::new(speakers.clone())), settings: dir.path().join("voice.json"), alone: ALONE_TIMEOUT }, sink);
        let (conn, mut sent) = Connection::loopback();
        voice.set_connection(conn, person(1));
        let body = CVoiceChatOneOnOneChatRequestedNotification { voice_chatid: Some(7), steamid_partner: Some(person(2)) }.encode_to_vec();
        assert!(voice.route("VoiceChatClient.NotifyOneOnOneChatRequested#1", &Packet { emsg: emsg::SERVICE_METHOD, header: Default::default(), body }, |_| true));
        voice.op(VoiceOp::Accept(person(2)));
        voice.op(VoiceOp::CallFriend(person(2)));
        wait(|| events.lock().unwrap().iter().any(|e| matches!(e, VoiceEvent::Ended(CallEnd::Failed(_)))), "the end");
        assert!(events.lock().unwrap().iter().all(|e| !matches!(e, VoiceEvent::State(s) if !s.incoming.is_empty())));
        assert!(sent.try_recv().is_err() && sound.heard().is_empty());
        assert_eq!(events.lock().unwrap()[0], VoiceEvent::Ready(false));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_alone_and_silent_for_long_leaves() {
    let steam = Steam::new();
    let time = Duration::from_millis(600);
    let (a, b) = (steam.sign_in_for(1, 440.0, time), steam.sign_in(2, 1000.0));
    a.voice.op(ROOM);
    wait(|| a.in_call(), "in the channel");
    // Whoever talks stays, and so does somebody in company.
    tokio::time::sleep(time * 2).await;
    assert!(a.in_call());
    b.voice.op(ROOM);
    wait(|| a.sees(&b).is_some(), "both in the channel");
    a.voice.op(VoiceOp::SetMuted(true));
    tokio::time::sleep(time * 2).await;
    assert!(a.in_call());
    b.voice.op(VoiceOp::Leave);
    wait(|| a.sees(&b).is_none(), "alone");
    assert!(a.in_call());
    wait(|| a.ended() == Some(CallEnd::Idle), "the end");
    assert_eq!(steam.asked(&a, "ChatRoom.LeaveVoiceChat"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_channel_is_joined_at_once() {
    let steam = Steam::new();
    let a = steam.sign_in(1, 440.0);
    a.voice.op(VoiceOp::NewRoom { group: 5 });
    wait(|| a.in_call(), "in the channel");
    assert_eq!(a.state().call.unwrap().target, CallTarget::Room { group: 5, room: 61 });
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_who_comes_or_goes_is_heard() {
    let steam = Steam::new();
    let all = [steam.sign_in(1, 440.0), steam.sign_in(2, 1000.0), steam.sign_in(3, 700.0)];
    let [a, b, c] = &all;
    // Silent people, so that the notes are all there is.
    all.iter().for_each(|u| u.voice.op(VoiceOp::SetMuted(true)));
    a.voice.op(ROOM);
    wait(|| a.in_call(), "in the channel");
    tokio::time::sleep(SETTLE).await;
    let notes = |from: usize| a.sound.heard()[from..].iter().any(|s| s.abs() > 0.02);
    assert!(!notes(0));
    b.voice.op(ROOM);
    wait(|| notes(0), "the notes for somebody new");
    wait(|| b.in_call(), "both in the channel");
    c.voice.op(ROOM);
    wait(|| c.in_call() && c.state().call.unwrap().people.len() == 3, "three in the channel");
    tokio::time::sleep(SETTLE).await;
    // All that they have heard since the start.
    assert!(c.sound.heard().iter().all(|s| s.abs() < 0.02), "who was there before makes no sound");
    assert!(a.hears_nothing(), "the notes are over");
    let before = a.sound.heard().len();
    b.voice.op(VoiceOp::Leave);
    wait(|| a.sees(b).is_none() && notes(before), "the notes for somebody who leaves");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_tells_the_chats_of_both() {
    let steam = Steam::new();
    let (a, b) = call(&steam);
    let lines = |u: &User| -> Vec<(SteamId, CallLine)> { u.events.lock().unwrap().iter().filter_map(|e| if let VoiceEvent::Line { friend, line, time } = e { assert!(*time > 1_700_000_000); Some((*friend, *line)) } else { None }).collect() };
    assert_eq!((lines(&a), lines(&b)), (vec![(b.me, CallLine::Called)], vec![(a.me, CallLine::Calls)]));
    b.voice.op(VoiceOp::Leave);
    wait(|| a.state() == VoiceState::default() && b.state() == VoiceState::default(), "the end");
    assert_eq!((lines(&a), lines(&b)), (vec![(b.me, CallLine::Called), (b.me, CallLine::Ended)], vec![(a.me, CallLine::Calls), (a.me, CallLine::EndedBy(b.me))]));
    assert_eq!(a.events.lock().unwrap()[0], VoiceEvent::Ready(true));
}
