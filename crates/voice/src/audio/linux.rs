//! Microphones and speakers through PulseAudio, which PipeWire serves too. Its
//! library is loaded at run time: without it there is no sound, and the rest of
//! Aurora runs.

use super::{Devices, OnFrame, OnTrouble, Pull, Stream};
use crate::codec::{FRAME, SAMPLE_RATE};
use libloading::Library;
use model::voice::AudioDevice;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const FLOAT32LE: c_int = 5;
/// The latency is that of the device too.
const ADJUST_LATENCY: c_int = 0x2000;
const FRAME_BYTES: usize = FRAME * 4;
/// Between two attempts to get sound when it doesn't open.
const RETRY: Duration = Duration::from_millis(500);
/// For the connection to the sound server, and for the list of devices.
const ANSWER: Duration = Duration::from_secs(2);
/// For a device. A headset that has to change to another profile takes a while.
const OPEN: Duration = Duration::from_secs(10);
/// How soon a thread notices that it is no longer wanted, in microseconds.
const LOOK: c_int = 100_000;

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

/// `pa_channel_map` and `pa_cvolume`: a number and 32 values of 4 bytes.
#[repr(C)]
struct PerChannel(u8, [u32; 32]);

/// The beginning of `pa_source_info`. That of `pa_sink_info` is the same, with
/// the number of its monitor in the last field.
#[repr(C)]
struct DeviceInfo {
    name: *const c_char,
    index: u32,
    description: *const c_char,
    sample_spec: SampleSpec,
    channel_map: PerChannel,
    owner_module: u32,
    volume: PerChannel,
    mute: c_int,
    monitor_of_sink: u32,
}

type OnDevice = unsafe extern "C" fn(*mut c_void, *const DeviceInfo, c_int, *mut c_void);
type List = unsafe extern "C" fn(*mut c_void, OnDevice, *mut c_void) -> *mut c_void;

/// libpulse.
struct Pulse {
    mainloop_new: unsafe extern "C" fn() -> *mut c_void,
    mainloop_api: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    mainloop_prepare: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    mainloop_poll: unsafe extern "C" fn(*mut c_void) -> c_int,
    mainloop_dispatch: unsafe extern "C" fn(*mut c_void) -> c_int,
    mainloop_free: unsafe extern "C" fn(*mut c_void),
    context_new: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    context_connect: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *const c_void) -> c_int,
    context_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    context_disconnect: unsafe extern "C" fn(*mut c_void),
    context_unref: unsafe extern "C" fn(*mut c_void),
    sources: List,
    sinks: List,
    operation_unref: unsafe extern "C" fn(*mut c_void),
    stream_new: unsafe extern "C" fn(*mut c_void, *const c_char, *const SampleSpec, *const c_void) -> *mut c_void,
    stream_record: unsafe extern "C" fn(*mut c_void, *const c_char, *const BufferAttr, c_int) -> c_int,
    stream_play: unsafe extern "C" fn(*mut c_void, *const c_char, *const BufferAttr, c_int, *const c_void, *mut c_void) -> c_int,
    stream_state: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_peek: unsafe extern "C" fn(*mut c_void, *mut *const c_void, *mut usize) -> c_int,
    stream_drop: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_writable: unsafe extern "C" fn(*mut c_void) -> usize,
    stream_write: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void, i64, c_int) -> c_int,
    stream_disconnect: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_unref: unsafe extern "C" fn(*mut c_void),
    _lib: Library,
}

const MISSING: &str = "Voice chat needs PulseAudio or PipeWire, which isn't installed.";

fn pulse() -> Result<&'static Pulse, String> {
    static API: OnceLock<Option<Pulse>> = OnceLock::new();
    let load = || unsafe {
        let lib = Library::new("libpulse.so.0")?;
        Ok(Pulse {
            mainloop_new: *lib.get(b"pa_mainloop_new\0")?,
            mainloop_api: *lib.get(b"pa_mainloop_get_api\0")?,
            mainloop_prepare: *lib.get(b"pa_mainloop_prepare\0")?,
            mainloop_poll: *lib.get(b"pa_mainloop_poll\0")?,
            mainloop_dispatch: *lib.get(b"pa_mainloop_dispatch\0")?,
            mainloop_free: *lib.get(b"pa_mainloop_free\0")?,
            context_new: *lib.get(b"pa_context_new\0")?,
            context_connect: *lib.get(b"pa_context_connect\0")?,
            context_state: *lib.get(b"pa_context_get_state\0")?,
            context_disconnect: *lib.get(b"pa_context_disconnect\0")?,
            context_unref: *lib.get(b"pa_context_unref\0")?,
            sources: *lib.get(b"pa_context_get_source_info_list\0")?,
            sinks: *lib.get(b"pa_context_get_sink_info_list\0")?,
            operation_unref: *lib.get(b"pa_operation_unref\0")?,
            stream_new: *lib.get(b"pa_stream_new\0")?,
            stream_record: *lib.get(b"pa_stream_connect_record\0")?,
            stream_play: *lib.get(b"pa_stream_connect_playback\0")?,
            stream_state: *lib.get(b"pa_stream_get_state\0")?,
            stream_peek: *lib.get(b"pa_stream_peek\0")?,
            stream_drop: *lib.get(b"pa_stream_drop\0")?,
            stream_writable: *lib.get(b"pa_stream_writable_size\0")?,
            stream_write: *lib.get(b"pa_stream_write\0")?,
            stream_disconnect: *lib.get(b"pa_stream_disconnect\0")?,
            stream_unref: *lib.get(b"pa_stream_unref\0")?,
            _lib: lib,
        })
    };
    API.get_or_init(|| load().inspect_err(|e: &libloading::Error| tracing::warn!("voice: {e}")).ok()).as_ref().ok_or_else(|| MISSING.into())
}

// ---------- the list of devices ----------

#[derive(Default)]
struct Found {
    devices: Vec<AudioDevice>,
    done: bool,
    /// Leave out what records the output of a speaker.
    microphones: bool,
}

unsafe extern "C" fn found(_: *mut c_void, info: *const DeviceInfo, end: c_int, found: *mut c_void) {
    let (found, info) = unsafe { (&mut *found.cast::<Found>(), info.as_ref()) };
    match info.filter(|_| end == 0) {
        None => found.done = true,
        Some(info) if found.microphones && info.monitor_of_sink != u32::MAX => {}
        Some(info) => {
            let text = |p: *const c_char| if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() };
            let (id, name) = (text(info.name), text(info.description));
            found.devices.push(AudioDevice { name: if name.is_empty() { id.clone() } else { name }, id });
        }
    }
}

/// A connection to the sound server, for the list of devices or one stream.
struct Context {
    api: &'static Pulse,
    main: *mut c_void,
    context: *mut c_void,
}

impl Context {
    fn new() -> Result<Self, String> {
        let api = pulse()?;
        unsafe {
            let main = (api.mainloop_new)();
            let context = (api.context_new)((api.mainloop_api)(main), c"Aurora".as_ptr());
            let c = Self { api, main, context };
            if (api.context_connect)(context, null(), 0, null()) < 0 {
                return Err("The sound server doesn't answer".into());
            }
            const READY: c_int = 4;
            c.until(ANSWER, || (api.context_state)(context) == READY)?;
            Ok(c)
        }
    }

    /// Waits for what the server says next, at most [`LOOK`]. False when it is gone.
    fn turn(&self) -> bool {
        const FAILED: c_int = 5;
        unsafe { (self.api.mainloop_prepare)(self.main, LOOK) >= 0 && (self.api.mainloop_poll)(self.main) >= 0 && (self.api.mainloop_dispatch)(self.main) >= 0 && (self.api.context_state)(self.context) < FAILED }
    }

    fn until(&self, most: Duration, done: impl Fn() -> bool) -> Result<(), String> {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > most || !self.turn() {
                return Err("The sound server doesn't answer".into());
            }
        }
        Ok(())
    }

    fn list(&self, list: List, microphones: bool) -> Result<Vec<AudioDevice>, String> {
        // It lives until the answer is complete, or else until the connection has ended.
        let into = Box::into_raw(Box::new(Found { microphones, ..Default::default() }));
        let operation = unsafe { list(self.context, found, into.cast()) };
        let r = if operation.is_null() { Err("The sound server doesn't answer".into()) } else { self.until(ANSWER, || unsafe { (*into).done }) };
        unsafe {
            if !operation.is_null() {
                (self.api.operation_unref)(operation);
            }
            if r.is_err() {
                // Nothing calls back after this.
                (self.api.context_disconnect)(self.context);
            }
            let found = Box::from_raw(into);
            r.map(|()| found.devices)
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            (self.api.context_disconnect)(self.context);
            (self.api.context_unref)(self.context);
            (self.api.mainloop_free)(self.main);
        }
    }
}

pub fn devices() -> Result<Devices, String> {
    let c = Context::new()?;
    Ok(Devices { inputs: c.list(c.api.sources, true)?, outputs: c.list(c.api.sinks, false)? })
}

// ---------- streams ----------

/// The state of a stream that runs. Lower ones come before it, and higher ones
/// mean that it failed or ended.
const READY: c_int = 2;

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Record,
    Play,
}

struct Sound {
    stream: *mut c_void,
    server: Context,
}

impl Sound {
    /// The chosen device, or the system's default one if it's gone. Gives up
    /// when `stop` is set.
    fn open(direction: Direction, device: Option<&str>, stop: &AtomicBool) -> Result<Self, String> {
        let chosen = device.map(|d| Self::open_one(direction, Some(d), stop));
        chosen.and_then(Result::ok).map_or_else(|| Self::open_one(direction, None, stop), Ok)
    }

    fn open_one(direction: Direction, device: Option<&str>, stop: &AtomicBool) -> Result<Self, String> {
        let api = pulse()?;
        let name = device.map(CString::new).transpose().map_err(|e| e.to_string())?;
        let name = name.as_ref().map_or(null(), |d| d.as_ptr());
        let spec = SampleSpec { format: FLOAT32LE, rate: SAMPLE_RATE, channels: 1 };
        // A frame at a time from the microphone, and three waiting for the speakers.
        let frame = FRAME_BYTES as u32;
        let attr = BufferAttr { maxlength: u32::MAX, tlength: 3 * frame, prebuf: 2 * frame, minreq: frame, fragsize: frame };
        let opened = Context::new().and_then(|server| {
            let sound = Self { stream: unsafe { (api.stream_new)(server.context, c"Voice chat".as_ptr(), &spec, null()) }, server };
            let asked = !sound.stream.is_null()
                && 0 <= unsafe {
                    match direction {
                        Direction::Record => (api.stream_record)(sound.stream, name, &attr, ADJUST_LATENCY),
                        Direction::Play => (api.stream_play)(sound.stream, name, &attr, ADJUST_LATENCY, null(), null_mut()),
                    }
                };
            if asked {
                sound.server.until(OPEN, || sound.state() >= READY || stop.load(Ordering::Relaxed))?;
            }
            if asked && sound.state() == READY { Ok(sound) } else { Err("refused".into()) }
        });
        opened.map_err(|e| {
            tracing::info!("voice: {device:?} didn't open ({e})");
            if direction == Direction::Record { "The microphone didn't open." } else { "The speakers didn't open." }.into()
        })
    }

    fn state(&self) -> c_int {
        unsafe { (self.server.api.stream_state)(self.stream) }
    }

    /// Waits for the next part. False when the stream is gone.
    fn wait(&self) -> bool {
        self.server.turn() && self.state() == READY
    }

    /// Adds what was recorded since the last time.
    fn read(&self, into: &mut Vec<f32>) {
        let api = self.server.api;
        loop {
            let (mut data, mut bytes) = (null(), 0);
            if unsafe { (api.stream_peek)(self.stream, &mut data, &mut bytes) } < 0 || bytes == 0 {
                return;
            }
            // Without data it is a hole in the recording.
            if !data.is_null() {
                let was = into.len();
                into.resize(was + bytes / 4, 0.0);
                unsafe { std::ptr::copy_nonoverlapping(data.cast::<u8>(), into[was..].as_mut_ptr().cast(), bytes / 4 * 4) };
            }
            unsafe { (api.stream_drop)(self.stream) };
        }
    }

    /// Whether there is room for another frame.
    fn wants(&self) -> bool {
        let room = unsafe { (self.server.api.stream_writable)(self.stream) };
        room != usize::MAX && room >= FRAME_BYTES
    }

    fn write(&self, frame: &[f32]) -> bool {
        const AFTER_THE_LAST: c_int = 0;
        unsafe { (self.server.api.stream_write)(self.stream, frame.as_ptr().cast(), size_of_val(frame), null(), 0, AFTER_THE_LAST) >= 0 }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if !self.stream.is_null() {
            unsafe {
                (self.server.api.stream_disconnect)(self.stream);
                (self.server.api.stream_unref)(self.stream);
            }
        }
    }
}

/// The thread ends within [`LOOK`], also while a device opens or gives nothing.
struct Running(Arc<AtomicBool>);

impl Stream for Running {}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Runs `part` again and again on a thread of its own, on a stream that is
/// opened again when the device or the sound server went away.
fn spawn(name: &str, direction: Direction, device: Option<&str>, mut on_trouble: OnTrouble, mut part: impl FnMut(&Sound) + Send + 'static) -> Box<dyn Stream> {
    let (stop, device) = (Arc::new(AtomicBool::new(false)), device.map(str::to_string));
    let flag = stop.clone();
    let body = move || {
        let stopped = || flag.load(Ordering::Relaxed);
        while !stopped() {
            match Sound::open(direction, device.as_deref(), &flag) {
                Ok(sound) => {
                    while !stopped() {
                        part(&sound);
                        if !sound.wait() {
                            break;
                        }
                    }
                }
                Err(_) if stopped() => {}
                Err(why) => {
                    on_trouble(why);
                    std::thread::sleep(RETRY);
                }
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(body) {
        tracing::warn!("voice: no thread for {name}: {e}");
    }
    Box::new(Running(stop))
}

pub fn open_input(device: Option<&str>, mut on_frame: OnFrame, on_trouble: OnTrouble) -> Box<dyn Stream> {
    let mut heard = Vec::new();
    spawn("voice-mic", Direction::Record, device, on_trouble, move |sound| {
        sound.read(&mut heard);
        let whole = heard.len() / FRAME * FRAME;
        heard[..whole].chunks_exact(FRAME).for_each(&mut on_frame);
        heard.drain(..whole);
    })
}

pub fn open_output(device: Option<&str>, mut pull: Pull, on_trouble: OnTrouble) -> Box<dyn Stream> {
    let mut frame = [0f32; FRAME];
    spawn("voice-speakers", Direction::Play, device, on_trouble, move |sound| {
        while sound.wants() {
            pull(&mut frame);
            if !sound.write(&frame) {
                break;
            }
        }
    })
}

/// These need a sound server, and must not reach the one of the person who runs
/// the tests: they only run where `AURORA_PRIVATE_SOUND` is set, beside a
/// PipeWire or PulseAudio of their own, whose process is `PULSE_PID`. They add
/// empty devices to it with `pactl`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pitch, tone};
    use std::process::Command;
    use std::sync::{Mutex, mpsc};

    /// An empty device: what is played to it is heard by the microphone of the
    /// same name.
    struct Cable {
        name: &'static str,
        modules: Vec<String>,
    }

    fn load(module: &[&str]) -> String {
        assert!(std::env::var_os("AURORA_PRIVATE_SOUND").is_some(), "only with a sound server of its own");
        let out = Command::new("pactl").arg("load-module").args(module).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().into()
    }

    impl Cable {
        fn new(name: &'static str) -> Self {
            let sink = load(&["module-null-sink", &format!("sink_name={name}"), &format!("sink_properties=device.description=Speakers-{name}")]);
            let mic = load(&["module-remap-source", &format!("source_name={name}-mic"), &format!("master={name}.monitor"), &format!("source_properties=device.description=Mic-{name}")]);
            let cable = Self { name, modules: vec![mic, sink] };
            let there = || devices().is_ok_and(|d| d.inputs.iter().any(|i| i.id == cable.mic()) && d.outputs.iter().any(|o| o.id == name));
            wait(there, "the device");
            cable
        }

        fn mic(&self) -> String {
            format!("{}-mic", self.name)
        }

        fn make_default(&self) {
            for (what, name) in [("set-default-sink", self.name), ("set-default-source", &self.mic())] {
                assert!(Command::new("pactl").args([what, name]).status().unwrap().success());
            }
        }
    }

    impl Drop for Cable {
        fn drop(&mut self) {
            for m in &self.modules {
                let _ = Command::new("pactl").args(["unload-module", m]).status();
            }
        }
    }

    fn wait(done: impl Fn() -> bool, what: &str) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "waited for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn play(device: Option<&str>, hz: f32) -> Box<dyn Stream> {
        let mut n = 0;
        let pull = move |out: &mut [f32]| {
            out.copy_from_slice(&tone(n, hz));
            n += 1;
        };
        open_output(device, Box::new(pull), Box::new(|_| {}))
    }

    type Heard = Arc<Mutex<Vec<f32>>>;

    fn record(device: Option<&str>) -> (Box<dyn Stream>, Heard) {
        let heard = Heard::default();
        let into = heard.clone();
        (open_input(device, Box::new(move |f| into.lock().unwrap().extend_from_slice(f)), Box::new(|_| {})), heard)
    }

    /// Waits until the last fifth of a second is a tone of `hz`.
    fn hears(heard: &Heard, hz: f32) {
        let now = || {
            let h = heard.lock().unwrap();
            h.len() > 10 * FRAME && (pitch(&h[h.len() - 10 * FRAME..]) - hz).abs() < 12.0
        };
        wait(now, &format!("{hz} Hz"));
    }

    #[test]
    #[ignore = "wants a sound server of its own, see AURORA_PRIVATE_SOUND"]
    fn devices_play_and_record_and_another_one_steps_in() {
        let spare = Cable::new("spare");
        spare.make_default();
        let chosen = Cable::new("chosen");
        let all = devices().unwrap();
        let names = |list: &[AudioDevice]| list.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
        assert!(names(&all.inputs).contains(&"Mic-chosen".into()), "{all:?}");
        assert!(names(&all.outputs).contains(&"Speakers-chosen".into()), "{all:?}");
        assert!(!all.inputs.iter().any(|d| d.id.ends_with(".monitor")), "{all:?}");

        let (mic, heard) = record(Some("chosen-mic"));
        let speakers = play(Some("chosen"), 440.0);
        hears(&heard, 440.0);
        let took = heard.lock().unwrap().len();
        assert_eq!(took % FRAME, 0, "whole frames");

        // Unplugged: both go on with the default devices.
        let (spare_mic, on_spare) = record(None);
        drop(chosen);
        hears(&on_spare, 440.0);
        hears(&heard, 440.0);
        drop((mic, speakers, spare_mic));

        // One that isn't there at all.
        let (_mic, heard) = record(Some("gone"));
        let _speakers = play(Some("gone too"), 1000.0);
        hears(&heard, 1000.0);
    }

    #[test]
    #[ignore = "wants a sound server of its own, see AURORA_PRIVATE_SOUND"]
    fn a_microphone_is_let_go_of_also_when_it_was_unplugged() {
        let streams = || String::from_utf8(Command::new("pactl").args(["list", "short", "source-outputs"]).output().unwrap().stdout).unwrap();
        let cable = Cable::new("only");
        let speaking = play(Some(cable.name), 440.0);
        let (mic, heard) = record(Some(&cable.mic()));
        hears(&heard, 440.0);
        assert!(!streams().is_empty());
        drop((speaking, cable));
        std::thread::sleep(Duration::from_millis(500));
        drop(mic);
        let start = Instant::now();
        wait(|| streams().is_empty(), "the end of the stream");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    #[ignore = "wants a sound server of its own, see AURORA_PRIVATE_SOUND"]
    fn a_microphone_that_comes_later_is_used() {
        let (say, trouble) = mpsc::channel();
        let heard = Heard::default();
        let into = heard.clone();
        let start = Instant::now();
        let _mic = open_input(None, Box::new(move |f| into.lock().unwrap().extend_from_slice(f)), Box::new(move |why| _ = say.send(why)));
        assert_eq!(trouble.recv_timeout(OPEN + 2 * ANSWER).as_deref(), Ok("The microphone didn't open."));
        println!("told after {:?}", start.elapsed());
        let cable = Cable::new("later");
        cable.make_default();
        let _speaking = play(Some(cable.name), 440.0);
        hears(&heard, 440.0);
    }

    #[test]
    #[ignore = "wants a sound server of its own, see AURORA_PRIVATE_SOUND"]
    fn nobody_waits_for_a_server_that_hangs() {
        let cable = Cable::new("slow");
        let speaking = play(Some(cable.name), 440.0);
        let server: i32 = std::env::var("PULSE_PID").unwrap().parse().unwrap();
        assert_eq!(unsafe { libc::kill(server, libc::SIGSTOP) }, 0);
        let start = Instant::now();
        let (say, trouble) = mpsc::channel();
        let heard = Heard::default();
        let into = heard.clone();
        let mic = open_input(Some(&cable.mic()), Box::new(move |f| into.lock().unwrap().extend_from_slice(f)), Box::new(move |why| _ = say.send(why)));
        let opened = start.elapsed();
        let why = trouble.recv_timeout(Duration::from_secs(8));
        unsafe { libc::kill(server, libc::SIGCONT) };
        assert!(opened < Duration::from_millis(100), "{opened:?}");
        assert_eq!(why.as_deref(), Ok("The microphone didn't open."));
        hears(&heard, 440.0);
        drop((mic, speaking));
    }

    #[test]
    #[ignore = "wants a sound server of its own, see AURORA_PRIVATE_SOUND"]
    fn the_microphone_test_records_one_device_and_plays_on_another() {
        use crate::{EngineConfig, MicTester, TestEvent};
        use model::voice::{MicTest, MicTestOp};
        let (from, to) = (Cable::new("test-from"), Cable::new("test-to"));
        let speaking = play(Some(from.name), 440.0);
        let (tx, events) = mpsc::channel();
        let config = EngineConfig { input: Some(from.mic()), output: Some(to.name.into()), ..Default::default() };
        let test = MicTester::start(config, Box::new(crate::audio::System), Box::new(move |e| _ = tx.send(e)));
        test.op(MicTestOp::Record);
        std::thread::sleep(Duration::from_millis(1500));
        test.op(MicTestOp::StopRecording);
        let seen: Vec<TestEvent> = std::iter::from_fn(|| events.recv_timeout(Duration::from_secs(5)).ok().filter(|e| *e != TestEvent::State(MicTest::Recorded))).collect();
        assert!(seen.iter().any(|e| matches!(e, TestEvent::Level(l) if *l > 0.2)), "{seen:?}");
        drop(speaking);
        let (_mic, heard) = record(Some(&to.mic()));
        test.op(MicTestOp::Play);
        hears(&heard, 440.0);
    }
}
