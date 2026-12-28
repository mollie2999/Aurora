//! Opus, the voice format Steam uses: 48 kHz, one channel, 20 ms packets.
//! The system's libopus is loaded at run time: without it there's no voice chat.

use libloading::Library;
use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in the 20 ms frames we work in.
pub const FRAME: usize = 960;
/// The longest a single Opus packet can decode to (120 ms).
pub const MAX_DECODED: usize = 5760;

const OK: c_int = 0;
const APPLICATION_VOIP: c_int = 2048;
const SIGNAL_VOICE: c_int = 3001;
const SET_BITRATE: c_int = 4002;
const SET_INBAND_FEC: c_int = 4012;
const SET_PACKET_LOSS_PERC: c_int = 4014;
const SET_DTX: c_int = 4016;
const SET_SIGNAL: c_int = 4024;

struct Api {
    encoder_create: unsafe extern "C" fn(i32, c_int, c_int, *mut c_int) -> *mut c_void,
    encoder_ctl: unsafe extern "C" fn(*mut c_void, c_int, ...) -> c_int,
    encode: unsafe extern "C" fn(*mut c_void, *const f32, c_int, *mut u8, i32) -> i32,
    encoder_destroy: unsafe extern "C" fn(*mut c_void),
    decoder_create: unsafe extern "C" fn(i32, c_int, *mut c_int) -> *mut c_void,
    decode: unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut f32, c_int, c_int) -> c_int,
    decoder_destroy: unsafe extern "C" fn(*mut c_void),
    _lib: Library,
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let load = || -> Result<Api, libloading::Error> {
            let lib = Library::new("libopus.so.0")?;
            Ok(Api {
                encoder_create: *lib.get(b"opus_encoder_create\0")?,
                encoder_ctl: *lib.get(b"opus_encoder_ctl\0")?,
                encode: *lib.get(b"opus_encode_float\0")?,
                encoder_destroy: *lib.get(b"opus_encoder_destroy\0")?,
                decoder_create: *lib.get(b"opus_decoder_create\0")?,
                decode: *lib.get(b"opus_decode_float\0")?,
                decoder_destroy: *lib.get(b"opus_decoder_destroy\0")?,
                _lib: lib,
            })
        };
        load().map_err(|e| {
            tracing::warn!("voice: {e}");
            "Voice chat needs the Opus library (libopus), which isn't installed.".into()
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether there is an Opus library, or what to tell the person.
pub fn check() -> Result<(), String> {
    api().map(|_| ())
}

fn describe(code: c_int) -> String {
    format!("Opus error {code}")
}

fn length(n: c_int) -> Result<usize, String> {
    usize::try_from(n).map_err(|_| describe(n))
}

pub struct Encoder {
    api: &'static Api,
    state: *mut c_void,
}

// The state is only ever used through `&mut self`.
unsafe impl Send for Encoder {}

impl Encoder {
    /// Set up for speech the way Steam's client does: loss recovery on, and
    /// almost nothing sent during silence.
    pub fn new() -> Result<Self, String> {
        let api = api()?;
        let mut err = 0;
        let state = unsafe { (api.encoder_create)(SAMPLE_RATE as i32, 1, APPLICATION_VOIP, &mut err) };
        if state.is_null() || err != OK {
            return Err(describe(err));
        }
        let e = Self { api, state };
        for (request, value) in [(SET_BITRATE, 32_000), (SET_SIGNAL, SIGNAL_VOICE), (SET_INBAND_FEC, 1), (SET_PACKET_LOSS_PERC, 5), (SET_DTX, 1)] {
            let r = unsafe { (api.encoder_ctl)(e.state, request, value) };
            if r != OK {
                return Err(describe(r));
            }
        }
        Ok(e)
    }

    /// Encode one 20 ms frame; returns the packet's length.
    pub fn encode(&mut self, pcm: &[f32], out: &mut [u8]) -> Result<usize, String> {
        assert_eq!(pcm.len(), FRAME);
        length(unsafe { (self.api.encode)(self.state, pcm.as_ptr(), FRAME as c_int, out.as_mut_ptr(), out.len() as i32) })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { (self.api.encoder_destroy)(self.state) }
    }
}

pub struct Decoder {
    api: &'static Api,
    state: *mut c_void,
}

// The state is only ever used through `&mut self`.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, String> {
        let api = api()?;
        let mut err = 0;
        let state = unsafe { (api.decoder_create)(SAMPLE_RATE as i32, 1, &mut err) };
        if state.is_null() || err != OK {
            return Err(describe(err));
        }
        Ok(Self { api, state })
    }

    fn run(&mut self, packet: Option<&[u8]>, out: &mut [f32], samples: usize, recover: bool) -> Result<usize, String> {
        assert!(samples <= out.len());
        let (data, len) = packet.map_or((std::ptr::null(), 0), |p| (p.as_ptr(), p.len() as i32));
        length(unsafe { (self.api.decode)(self.state, data, len, out.as_mut_ptr(), samples as c_int, recover.into()) })
    }

    /// Decode a packet; returns how many samples were written.
    pub fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<usize, String> {
        self.run(Some(packet), out, out.len(), false)
    }

    /// Rebuild a lost 20 ms frame from the recovery data in the packet after it.
    pub fn recover(&mut self, next_packet: &[u8], out: &mut [f32]) -> Result<usize, String> {
        self.run(Some(next_packet), out, FRAME, true)
    }

    /// Make up 20 ms to hide a lost packet.
    pub fn conceal(&mut self, out: &mut [f32]) -> Result<usize, String> {
        self.run(None, out, FRAME, false)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { (self.api.decoder_destroy)(self.state) }
    }
}

// The sound goes through libopus, which is loaded at run time and is missing on the Windows of CI.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testing::{pitch, tone};

    #[test]
    fn a_tone_survives_encoding() {
        let (mut e, mut d) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        let mut heard = Vec::new();
        for f in 0..50 {
            let mut packet = [0u8; 400];
            let n = e.encode(&tone(f, 440.0), &mut packet).unwrap();
            let mut pcm = [0f32; FRAME];
            assert_eq!(d.decode(&packet[..n], &mut pcm).unwrap(), FRAME);
            heard.extend_from_slice(&pcm);
        }
        let hz = pitch(&heard[FRAME * 10..]);
        assert!((hz - 440.0).abs() < 8.0, "heard {hz} Hz");
    }

    #[test]
    fn silence_costs_almost_nothing() {
        let mut e = Encoder::new().unwrap();
        let mut sizes = Vec::new();
        for _ in 0..100 {
            let mut packet = [0u8; 400];
            sizes.push(e.encode(&[0.0; FRAME], &mut packet).unwrap());
        }
        // Almost every frame is the 1-byte "still silent" marker, with a small
        // refresh of the background noise now and then.
        let tiny = sizes[50..].iter().filter(|n| **n <= 2).count();
        assert!(tiny >= 40, "{sizes:?}");
        assert!(sizes[50..].iter().all(|n| *n < 60), "{sizes:?}");
    }

    #[test]
    fn a_lost_packet_is_covered() {
        let (mut e, mut d) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        let mut last = Vec::new();
        for f in 0..30 {
            let mut packet = [0u8; 400];
            let n = e.encode(&tone(f, 440.0), &mut packet).unwrap();
            let mut pcm = [0f32; FRAME];
            d.decode(&packet[..n], &mut pcm).unwrap();
            last = packet[..n].to_vec();
        }
        let mut pcm = [0f32; FRAME];
        assert_eq!(d.conceal(&mut pcm).unwrap(), FRAME);
        assert_eq!(d.recover(&last, &mut pcm).unwrap(), FRAME);
    }
}
