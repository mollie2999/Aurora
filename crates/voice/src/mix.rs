//! Evens out each person's packets, hides lost ones, and mixes everyone.

use crate::codec::{Decoder, FRAME, MAX_DECODED};
use model::voice::{MOST_VOLUME, MOST_VOLUME_OF_ONE};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// Packets to hold before starting to play someone (40 ms of cushion).
const PREBUFFER: usize = 2;
/// More than this waiting means we've fallen behind: skip ahead.
const MAX_QUEUE: usize = 15;
const KEEP_AFTER_SKIP: usize = 4;
/// How many lost frames in a row to make up before going quiet.
const MAX_CONCEAL: u32 = 5;
/// Louder than this counts as talking.
const TALKING_LEVEL: f32 = 0.012;
/// Frames someone still counts as talking after they go quiet (300 ms).
const TALKING_HOLD: u32 = 15;
/// Nobody beyond this many is heard: each one needs a decoder, about 130 KB.
const MOST_SPEAKERS: usize = 100;

struct Speaker {
    decoder: Decoder,
    queue: BTreeMap<u64, Vec<u8>>,
    /// The next packet to play; `None` while filling the cushion.
    next: Option<u64>,
    decoded: VecDeque<f32>,
    concealed: u32,
    gain: f32,
    talking: u32,
    loud: Loudness,
}

impl Speaker {
    fn new(gain: f32) -> Result<Self, String> {
        Ok(Self { decoder: Decoder::new()?, queue: BTreeMap::new(), next: None, decoded: VecDeque::new(), concealed: 0, gain, talking: 0, loud: Loudness::default() })
    }

    fn push(&mut self, seq: u64, payload: &[u8]) {
        if self.next.is_some_and(|n| seq < n) {
            return; // too late
        }
        self.queue.insert(seq, payload.to_vec());
        if self.queue.len() > MAX_QUEUE {
            while self.queue.len() > KEEP_AFTER_SKIP {
                self.queue.pop_first();
            }
            if self.next.is_some() {
                self.next = self.queue.keys().next().copied();
            }
        }
    }

    /// Decode the next packet's worth of sound; false when there's none.
    fn decode_next(&mut self) -> bool {
        let mut pcm = [0f32; MAX_DECODED];
        let mut next = match self.next {
            Some(n) => n,
            None => {
                if self.queue.len() < PREBUFFER {
                    return false;
                }
                *self.queue.keys().next().expect("the queue isn't empty")
            }
        };
        let n = if let Some(first) = self.queue.keys().next().copied() {
            // What was made up while nothing came stands for the packets that
            // turn out to be missing now.
            next = first.min(next + u64::from(std::mem::take(&mut self.concealed)));
            self.next = Some(next + 1);
            if let Some(packet) = self.queue.remove(&next) {
                self.decoder.decode(&packet, &mut pcm)
            } else {
                // A packet is missing but later ones are here.
                match self.queue.get(&(next + 1)) {
                    Some(after) => self.decoder.recover(after, &mut pcm),
                    None => self.decoder.conceal(&mut pcm),
                }
            }
        } else {
            // Nothing is coming: they stopped talking, or packets are late.
            // The numbers stand still while somebody is silent, so the next
            // packet is still the one we wait for.
            if self.concealed >= MAX_CONCEAL {
                self.next = None;
                self.concealed = 0;
                return false;
            }
            self.concealed += 1;
            self.decoder.conceal(&mut pcm)
        };
        match n {
            Ok(n) => {
                self.decoded.extend(&pcm[..n]);
                true
            }
            Err(e) => {
                tracing::debug!("voice: {e}");
                false
            }
        }
    }

    /// Add this person's next 20 ms to `out`.
    fn mix_into(&mut self, out: &mut [f32]) {
        while self.decoded.len() < FRAME {
            if !self.decode_next() {
                break;
            }
        }
        if self.decoded.len() < FRAME {
            // Not enough for a whole frame: wait, rather than play a click.
            if self.next.is_none() {
                self.decoded.clear();
            }
            self.talking = self.talking.saturating_sub(1);
            self.loud.frame(0.0);
            return;
        }
        let mut power = 0.0;
        for slot in out.iter_mut().take(FRAME) {
            let s = self.decoded.pop_front().unwrap_or(0.0);
            power += s * s;
            *slot += s * self.gain;
        }
        let level = (power / FRAME as f32).sqrt();
        self.loud.frame(level);
        if level > TALKING_LEVEL {
            self.talking = TALKING_HOLD;
        } else {
            self.talking = self.talking.saturating_sub(1);
        }
    }
}

/// How loud somebody is, for the line beside their picture. As in Steam's client
/// it rises at once and falls more slowly, and a normal voice reaches the end.
#[derive(Clone, Copy, Default)]
pub(crate) struct Loudness(f32);

impl Loudness {
    /// The next 20 ms.
    pub fn frame(&mut self, level: f32) {
        self.0 = level.max(self.0 * 0.896);
    }

    /// 1 to 100, in steps of 5 so that a steady voice is no news.
    pub fn percent(self) -> u8 {
        ((self.0 * 1.2 * 3.2 * 20.0).round() * 5.0).clamp(1.0, 100.0) as u8
    }
}

/// Everyone we're hearing, by their stream number (SSRC).
#[derive(Default)]
pub struct Mixer {
    /// The streams that Steam has named.
    expected: Vec<u32>,
    speakers: HashMap<u32, Speaker>,
    gains: HashMap<u32, f32>,
    master: f32,
    deaf: bool,
}

impl Mixer {
    pub fn new(master: f32) -> Self {
        Self { master, ..Default::default() }
    }

    /// A packet of a stream that nobody has named is dropped.
    pub fn push(&mut self, ssrc: u32, seq: u64, payload: &[u8]) {
        if !self.expected.contains(&ssrc) {
            return;
        }
        if !self.speakers.contains_key(&ssrc) {
            let gain = self.gains.get(&ssrc).copied().unwrap_or(1.0);
            match Speaker::new(gain) {
                Ok(s) => {
                    self.speakers.insert(ssrc, s);
                }
                Err(e) => {
                    tracing::warn!("voice: no decoder: {e}");
                    return;
                }
            }
        }
        if let Some(s) = self.speakers.get_mut(&ssrc) {
            s.push(seq, payload);
        }
    }

    /// One person's volume, 0 to 2 like Steam's.
    pub fn set_gain(&mut self, ssrc: u32, gain: f32) {
        let gain = gain.clamp(0.0, MOST_VOLUME_OF_ONE);
        self.gains.insert(ssrc, gain);
        if let Some(s) = self.speakers.get_mut(&ssrc) {
            s.gain = gain;
        }
    }

    pub fn set_master(&mut self, gain: f32) {
        self.master = gain.clamp(0.0, MOST_VOLUME);
    }

    pub fn set_deaf(&mut self, deaf: bool) {
        self.deaf = deaf;
    }

    /// The streams to play, replacing the last list. The others are forgotten.
    pub fn expect(&mut self, ssrcs: &[u32]) {
        if ssrcs.len() > MOST_SPEAKERS {
            tracing::warn!("voice: {} people, and only {MOST_SPEAKERS} are heard", ssrcs.len());
        }
        self.expected = ssrcs.iter().take(MOST_SPEAKERS).copied().collect();
        self.speakers.retain(|id, _| self.expected.contains(id));
    }

    /// The next 20 ms of everyone together.
    pub fn pull(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        for s in self.speakers.values_mut() {
            s.mix_into(out);
        }
        if self.deaf {
            out.fill(0.0);
            return;
        }
        for s in out.iter_mut() {
            // Keeps several loud people from clipping harshly.
            *s = soft_clip(*s * self.master);
        }
    }

    /// Who's talking right now and how loud, sorted.
    pub fn talking(&self) -> Vec<(u32, u8)> {
        let mut v: Vec<(u32, u8)> = self.speakers.iter().filter(|(_, s)| s.talking > 0).map(|(id, s)| (*id, s.loud.percent())).collect();
        v.sort_unstable();
        v
    }
}

fn soft_clip(s: f32) -> f32 {
    if s.abs() <= 0.8 { s } else { s.signum() * (0.8 + 0.2 * (1.0 - (-(s.abs() - 0.8) / 0.2).exp())) }
}

// The sound goes through libopus, which is loaded at run time and is missing on the Windows of CI.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::codec::Encoder;
    use crate::testing::{pitch, tone};

    /// One that plays the streams 1 and 2.
    fn mixer() -> Mixer {
        let mut m = Mixer::new(1.0);
        m.expect(&[1, 2]);
        m
    }

    fn packets(hz: f32, n: usize) -> Vec<Vec<u8>> {
        let mut e = Encoder::new().unwrap();
        (0..n)
            .map(|f| {
                let mut p = [0u8; 400];
                let len = e.encode(&tone(f, hz), &mut p).unwrap();
                p[..len].to_vec()
            })
            .collect()
    }

    fn pull_all(m: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut all = Vec::new();
        for _ in 0..frames {
            let mut f = [0f32; FRAME];
            m.pull(&mut f);
            all.extend_from_slice(&f);
        }
        all
    }

    /// Packets arriving in step with playback, like a real call.
    fn play(m: &mut Mixer, people: &[(u32, &[Vec<u8>])]) -> Vec<f32> {
        let n = people.iter().map(|(_, p)| p.len()).max().unwrap_or(0);
        let mut all = Vec::new();
        for i in 0..n {
            for (id, packets) in people {
                if let Some(p) = packets.get(i) {
                    m.push(*id, i as u64, p);
                }
            }
            all.extend(pull_all(m, 1));
        }
        all
    }

    fn who(m: &Mixer) -> Vec<u32> {
        m.talking().into_iter().map(|(id, _)| id).collect()
    }

    #[test]
    fn the_loudness_rises_at_once_and_falls_slowly() {
        let mut l = Loudness::default();
        assert_eq!(l.percent(), 1);
        l.frame(0.13);
        assert_eq!(l.percent(), 50);
        l.frame(0.0);
        assert_eq!(l.percent(), 45);
        (0..60).for_each(|_| l.frame(0.0));
        assert_eq!(l.percent(), 1);
        l.frame(0.9);
        assert_eq!(l.percent(), 100);
    }

    fn loudness(pcm: &[f32]) -> f32 {
        (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt()
    }

    #[test]
    fn waits_for_a_cushion_then_plays() {
        let mut m = mixer();
        let ps = packets(440.0, 40);
        m.push(1, 100, &ps[0]);
        assert_eq!(loudness(&pull_all(&mut m, 1)), 0.0, "one packet isn't enough to start");
        for (i, p) in ps.iter().enumerate().skip(1) {
            m.push(1, 100 + i as u64, p);
            let mut f = [0f32; FRAME];
            m.pull(&mut f);
        }
        assert_eq!(who(&m), [1]);
    }

    #[test]
    fn out_of_order_packets_play_in_order() {
        let ps = packets(440.0, 60);
        let mut m = mixer();
        let mut heard = Vec::new();
        for chunk in (0..60u64).collect::<Vec<_>>().chunks(2) {
            for &i in chunk.iter().rev() {
                m.push(1, i, &ps[i as usize]);
            }
            heard.extend(pull_all(&mut m, 2));
        }
        let hz = pitch(&heard[FRAME * 15..FRAME * 50]);
        assert!((hz - 440.0).abs() < 12.0, "heard {hz} Hz");
    }

    #[test]
    fn a_lost_packet_doesnt_stop_the_sound() {
        let ps = packets(440.0, 60);
        let mut m = mixer();
        let mut heard = Vec::new();
        for i in 0..60u64 {
            if i != 30 {
                m.push(1, i, &ps[i as usize]);
            }
            heard.extend(pull_all(&mut m, 1));
        }
        let around_gap = &heard[FRAME * 29..FRAME * 35];
        assert!(around_gap.chunks(FRAME).all(|f| loudness(f) > 0.05), "a silent hole in the sound");
    }

    #[test]
    fn volume_per_person_and_deafen() {
        let ps = packets(440.0, 50);
        let mut m = mixer();
        m.set_gain(1, 0.0);
        let heard = play(&mut m, &[(1, &ps)]);
        assert_eq!(loudness(&heard), 0.0, "person 1 is at zero");
        assert_eq!(who(&m), [1], "still shown as talking when turned down");

        let mut m = mixer();
        let heard = play(&mut m, &[(2, &ps[..40])]);
        assert!(loudness(&heard[FRAME * 8..]) > 0.1);
        m.set_deaf(true);
        for (i, p) in ps[40..].iter().enumerate() {
            m.push(2, 40 + i as u64, p);
        }
        assert_eq!(loudness(&pull_all(&mut m, 5)), 0.0, "deafened");
        assert_eq!(who(&m), [2], "you can still see who's talking");
    }

    #[test]
    fn nothing_is_lost_when_somebody_talks_again_after_a_short_pause() {
        for pause in 1..=MAX_CONCEAL as usize + 2 {
            let (before, after) = (packets(440.0, 20), packets(1000.0, 20));
            let mut m = mixer();
            play(&mut m, &[(1, &before)]);
            // The sender is silent, and its packet numbers stand still.
            pull_all(&mut m, PREBUFFER + pause);
            let mut heard = Vec::new();
            for (i, p) in after.iter().enumerate() {
                m.push(1, (before.len() + i) as u64, p);
                heard.extend(pull_all(&mut m, 1));
            }
            heard.extend(pull_all(&mut m, PREBUFFER));
            let full = heard.chunks(FRAME).filter(|f| loudness(f) > 0.1 && pitch(f) > 800.0).count();
            // The first frame can be spoilt by the end of the tone before.
            assert!(full >= after.len() - 1, "after a pause of {pause}: {full} frames of {}", after.len());
        }
    }

    #[test]
    fn a_gap_is_hidden_once() {
        let ps = packets(440.0, 60);
        let mut m = mixer();
        play(&mut m, &[(1, &ps[..30])]);
        // Three packets are lost, and nothing else comes until the next one.
        pull_all(&mut m, PREBUFFER + 3);
        m.push(1, 33, &ps[33]);
        pull_all(&mut m, 1);
        assert!(m.speakers[&1].queue.is_empty(), "the packet after the gap plays at once, without a second gap before it");
    }

    #[test]
    fn two_people_are_mixed() {
        let (a, b) = (packets(300.0, 50), packets(1000.0, 50));
        let mut m = mixer();
        let all = play(&mut m, &[(1, &a), (2, &b)]);
        assert_eq!(who(&m), [1, 2]);
        let hz = pitch(&all[FRAME * 10..]);
        assert!(hz > 320.0, "both are in the mix ({hz} Hz)");
    }

    #[test]
    fn only_the_streams_that_were_named_are_played() {
        let ps = packets(440.0, 3);
        let mut m = Mixer::new(1.0);
        let fill = |m: &mut Mixer| (0..1000).for_each(|s| m.push(s, 0, &ps[0]));
        fill(&mut m);
        assert!(m.speakers.is_empty());
        m.expect(&[7, 8]);
        fill(&mut m);
        assert_eq!(m.speakers.len(), 2);
        m.expect(&[8]);
        m.push(7, 1, &ps[1]);
        assert_eq!(m.speakers.keys().collect::<Vec<_>>(), [&8], "a late packet does not bring somebody back");
        m.expect(&(0..1000).collect::<Vec<_>>());
        fill(&mut m);
        assert_eq!(m.speakers.len(), MOST_SPEAKERS);
    }

    #[test]
    fn falling_far_behind_skips_ahead() {
        let ps = packets(440.0, 60);
        let mut m = mixer();
        for (i, p) in ps.iter().enumerate() {
            m.push(1, i as u64, p);
        }
        let s = m.speakers.get(&1).unwrap();
        assert!(s.queue.len() <= MAX_QUEUE, "{} waiting", s.queue.len());
    }

    #[test]
    fn a_person_who_stops_goes_quiet() {
        let ps = packets(440.0, 12);
        let mut m = mixer();
        for (i, p) in ps.iter().enumerate() {
            m.push(1, i as u64, p);
        }
        pull_all(&mut m, 12 + MAX_CONCEAL as usize + TALKING_HOLD as usize + 2);
        assert!(m.talking().is_empty());
        assert_eq!(loudness(&pull_all(&mut m, 2)), 0.0);
    }

    #[test]
    fn loud_mixes_stay_in_range() {
        for s in [-4.0f32, -1.0, 0.0, 0.5, 1.0, 4.0] {
            assert!(soft_clip(s).abs() <= 1.0);
        }
        assert_eq!(soft_clip(0.5), 0.5);
    }
}
