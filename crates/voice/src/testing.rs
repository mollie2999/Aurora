//! Stand-ins for tests: a voice server in memory, where what one person sends
//! reaches the others of the call, and sound without devices.

use crate::audio::{Backend, OnFrame, OnTrouble, Pull, Stream};
use crate::codec::{FRAME, SAMPLE_RATE};
use crate::sdp::{Description, LocalOffer};
use crate::transport::{Transport, TransportEvent};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Held by tests that keep a key pressed, or let go of all of them.
pub static KEYBOARD: Mutex<()> = Mutex::new(());

type Lose = Box<dyn FnMut(u32, u64) -> bool + Send>;

#[derive(Default)]
struct Inner {
    /// How many connections there have been.
    count: u32,
    links: HashMap<u32, Sender<TransportEvent>>,
    /// Who gets the packets of a stream, and under which number.
    routes: HashMap<u32, Vec<(u32, u32)>>,
    /// How many packets came in for each stream.
    arrived: HashMap<u32, usize>,
    /// Decides by stream and packet number which ones get lost.
    lose: Option<Lose>,
}

/// The server. A clone is the same one.
#[derive(Clone, Default)]
pub struct Exchange(Arc<Mutex<Inner>>);

impl Exchange {
    /// A new connection to it.
    pub fn connect(&self) -> Box<dyn Transport> {
        let mut inner = self.0.lock().unwrap();
        inner.count += 1;
        let ssrc = 1000 + inner.count;
        let (tx, rx) = mpsc::channel();
        inner.links.insert(ssrc, tx);
        Box::new(MemoryTransport { ssrc, rx, exchange: self.clone(), speakers: Vec::new() })
    }

    /// The answer to an offer, and the stream number that the offer names.
    /// `speakers` are the streams that the server has already.
    pub fn answer(&self, offer: &str, speakers: &[u32]) -> (String, u32) {
        let offer = Description::from_json(offer).expect("an offer that can be read");
        let mut text = String::from("a=ice-lite\r\na=ice-ufrag:u\r\na=ice-pwd:p\r\na=fingerprint:sha-256 00\r\na=setup:passive\r\na=rtpmap:111 opus/48000/2\r\n");
        for ssrc in speakers {
            text += &format!("a=ssrc:{ssrc} cname:x\r\n");
        }
        (crate::sdp::wrap("answer", &text), offer.ssrcs[0])
    }

    /// These hear each other, and nobody else from now on.
    pub fn group(&self, ssrcs: &[u32]) {
        let mut inner = self.0.lock().unwrap();
        for from in ssrcs {
            inner.routes.insert(*from, ssrcs.iter().filter(|to| *to != from).map(|to| (*to, *from)).collect());
        }
    }

    /// Sends the packets of a stream back to it, as those of stream `under`.
    pub fn echo(&self, ssrc: u32, under: u32) {
        self.0.lock().unwrap().routes.insert(ssrc, vec![(ssrc, under)]);
    }

    /// Loses the packets for which `lose` is true.
    pub fn lose(&self, lose: impl FnMut(u32, u64) -> bool + Send + 'static) {
        self.0.lock().unwrap().lose = Some(Box::new(lose));
    }

    /// Cuts one connection for good.
    pub fn cut(&self, ssrc: u32) {
        self.0.lock().unwrap().links.remove(&ssrc);
    }

    /// How many packets of a stream arrived.
    pub fn arrived(&self, ssrc: u32) -> usize {
        self.0.lock().unwrap().arrived.get(&ssrc).copied().unwrap_or(0)
    }
}

struct MemoryTransport {
    ssrc: u32,
    rx: Receiver<TransportEvent>,
    exchange: Exchange,
    speakers: Vec<u32>,
}

impl Transport for MemoryTransport {
    fn ssrc(&self) -> u32 {
        self.ssrc
    }

    fn offer(&mut self) -> String {
        LocalOffer { session_id: 1, ufrag: "u".into(), pwd: "p".into(), fingerprint: "sha-256 00".into(), opus_pt: 111, ssrc: self.ssrc }.to_json()
    }

    fn apply_answer(&mut self, answer: &Description) -> Result<(), String> {
        if answer.kind != "answer" {
            return Err(format!("expected an answer, got {}", answer.kind));
        }
        self.expect_speakers(&answer.ssrcs);
        if let Some(tx) = self.exchange.0.lock().unwrap().links.get(&self.ssrc) {
            let _ = tx.send(TransportEvent::Connected);
        }
        Ok(())
    }

    fn expect_speakers(&mut self, ssrcs: &[u32]) {
        self.speakers = ssrcs.to_vec();
    }

    fn send_audio(&mut self, seq: u64, _time: u32, payload: &[u8]) {
        let mut inner = self.exchange.0.lock().unwrap();
        let Inner { links, routes, arrived, lose, .. } = &mut *inner;
        if lose.as_mut().is_some_and(|lose| lose(self.ssrc, seq)) {
            return;
        }
        *arrived.entry(self.ssrc).or_default() += 1;
        for (to, under) in routes.get(&self.ssrc).into_iter().flatten() {
            if let Some(tx) = links.get(to) {
                let _ = tx.send(TransportEvent::Audio { ssrc: *under, seq, payload: payload.to_vec() });
            }
        }
    }

    fn step(&mut self, max_wait: Duration, events: &mut Vec<TransportEvent>) -> Result<(), String> {
        let mut wait = max_wait;
        loop {
            match self.rx.recv_timeout(wait) {
                // A stream that nobody told us about is dropped, as over a network.
                Ok(TransportEvent::Audio { ssrc, .. }) if !self.speakers.contains(&ssrc) => {}
                Ok(e) => events.push(e),
                Err(RecvTimeoutError::Timeout) => return Ok(()),
                Err(RecvTimeoutError::Disconnected) => return Err("the connection was cut".into()),
            }
            wait = Duration::ZERO;
        }
    }
}

impl Drop for MemoryTransport {
    fn drop(&mut self) {
        self.exchange.cut(self.ssrc);
    }
}

/// 20 ms of a tone, `frame` frames after its beginning.
pub fn tone(frame: usize, hz: f32) -> Vec<f32> {
    (0..FRAME).map(|i| (((frame * FRAME + i) as f32 / SAMPLE_RATE as f32) * hz * std::f32::consts::TAU).sin() * 0.3).collect()
}

/// The pitch of a signal from how often it crosses zero.
pub fn pitch(pcm: &[f32]) -> f32 {
    let crossings = pcm.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f32;
    crossings / 2.0 / (pcm.len() as f32 / SAMPLE_RATE as f32)
}

#[derive(Default)]
struct Sound {
    /// The tone that each microphone hears. The key is the device, `None` the
    /// default one.
    mics: HashMap<Option<String>, f32>,
    heard: Vec<f32>,
    /// The output that was opened last.
    output: Option<String>,
    no_speakers: bool,
}

/// Microphones that hear a tone, and speakers that keep what they play. A clone
/// is the same.
#[derive(Clone, Default)]
pub struct FakeSound(Arc<Mutex<Sound>>);

impl FakeSound {
    /// With a default microphone. There is none in `FakeSound::default()`.
    pub fn new(hz: f32) -> Self {
        let sound = Self::default();
        sound.add_microphone(None, hz);
        sound
    }

    pub fn add_microphone(&self, device: Option<&str>, hz: f32) {
        self.0.lock().unwrap().mics.insert(device.map(String::from), hz);
    }

    pub fn remove_microphone(&self, device: Option<&str>) {
        self.0.lock().unwrap().mics.remove(&device.map(String::from));
    }

    pub fn plug_speakers(&self, there: bool) {
        self.0.lock().unwrap().no_speakers = !there;
    }

    /// Everything the speakers have played, silence too.
    pub fn heard(&self) -> Vec<f32> {
        self.0.lock().unwrap().heard.clone()
    }

    pub fn output(&self) -> Option<String> {
        self.0.lock().unwrap().output.clone()
    }

    /// Waits until the speakers play a tone, from now on. A tenth of a second
    /// at a time, and most of five of them have to be right: a busy computer
    /// drops some.
    pub fn plays(&self, hz: f32) -> bool {
        let start = self.0.lock().unwrap().heard.len();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            let heard = self.0.lock().unwrap().heard[start..].to_vec();
            let loud = |p: &&[f32]| p.iter().map(|s| s * s).sum::<f32>() / p.len() as f32 > 0.003;
            let right: Vec<bool> = heard.chunks(FRAME * 5).filter(loud).map(|p| (pitch(p) - hz).abs() < 20.0).collect();
            if right.len() >= 5 && right[right.len() - 5..].iter().filter(|r| **r).count() >= 3 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// Whether the speakers stay silent for this long.
    pub fn stays_silent(&self, time: Duration) -> bool {
        let start = self.0.lock().unwrap().heard.len();
        std::thread::sleep(time);
        self.0.lock().unwrap().heard[start..].iter().all(|s| s.abs() < 0.02)
    }
}

struct Ticking(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Stream for Ticking {}

impl Drop for Ticking {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        if let Some(t) = self.1.take() {
            let _ = t.join();
        }
    }
}

fn every_20ms(mut f: impl FnMut(usize) + Send + 'static) -> Box<dyn Stream> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let t = std::thread::spawn(move || {
        let mut next = Instant::now();
        let mut n = 0;
        while !flag.load(Ordering::Relaxed) {
            f(n);
            n += 1;
            next += Duration::from_millis(20);
            let now = Instant::now();
            // A stalled test machine must not fire a burst of catch-up
            // callbacks: that floods the mixer with empty pulls or drops
            // microphone frames. Skip missed ticks and stay at 20 ms pace.
            if next <= now {
                next = now + Duration::from_millis(20);
            }
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    });
    Box::new(Ticking(stop, Some(t)))
}

impl Backend for FakeSound {
    fn open_input(&self, device: Option<&str>, mut on_frame: OnFrame, mut on_trouble: OnTrouble) -> Box<dyn Stream> {
        let (sound, device) = (self.0.clone(), device.map(String::from));
        let mut gave = false;
        every_20ms(move |n| {
            let hz = sound.lock().unwrap().mics.get(&device).copied();
            match hz {
                Some(hz) => {
                    gave = true;
                    on_frame(&tone(n, hz));
                }
                // One that was unplugged only stops, as with PipeWire.
                None if gave => {}
                None => on_trouble("no microphone".into()),
            }
        })
    }

    fn open_output(&self, device: Option<&str>, mut pull: Pull, mut on_trouble: OnTrouble) -> Box<dyn Stream> {
        self.0.lock().unwrap().output = device.map(String::from);
        let sound = self.0.clone();
        every_20ms(move |_| {
            if sound.lock().unwrap().no_speakers {
                return on_trouble("no speakers".into());
            }
            let mut f = [0f32; FRAME];
            pull(&mut f);
            sound.lock().unwrap().heard.extend_from_slice(&f);
        })
    }
}
