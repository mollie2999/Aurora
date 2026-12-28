//! The key in windows of X11, where most games run, also on a Wayland desktop.
//!
//! The server tells of every key and button here, not only of ours. The others
//! are dropped where they come in.

use super::{KeyState, Seen};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
use x11rb::protocol::xproto::ConnectionExt as _;

/// How soon the thread notices that it is no longer wanted.
const LOOK_MS: i32 = 100;

pub struct Watch(Arc<AtomicBool>);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Watch {
    /// `codes` are numbers of Linux, `button` one of X11.
    pub fn start(codes: &'static [u8], button: Option<u8>, state: KeyState) -> Option<Self> {
        std::env::var_os("DISPLAY")?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let body = move || {
            if let Err(e) = run(codes, button, &state, &flag) {
                tracing::info!("voice: no keys from X11 ({e})");
            }
            state.set(Seen::X11, false);
        };
        std::thread::Builder::new().name("voice-key-x11".into()).spawn(body).ok()?;
        Some(Self(stop))
    }
}

fn run(codes: &[u8], button: Option<u8>, state: &KeyState, stop: &AtomicBool) -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    // Since 2.1 the raw events also come while a game has grabbed the keyboard.
    conn.xinput_xi_query_version(2, 2)?.reply()?;
    let mask = if button.is_some() { XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE } else { XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE };
    let root = conn.setup().roots[screen].root;
    conn.xinput_xi_select_events(root, &[EventMask { deviceid: Device::ALL_MASTER.into(), mask: vec![mask] }])?.check()?;
    let key = |detail: u32| codes.iter().any(|c| number(*c) == detail);
    let still_held = || -> Result<bool, x11rb::errors::ReplyError> {
        Ok(match button {
            None => {
                let keys = conn.query_keymap()?.reply()?.keys;
                codes.iter().any(|c| is_set(&keys, number(*c)))
            }
            Some(b) => {
                let pointer = conn.xinput_xi_get_client_pointer(x11rb::NONE)?.reply()?.deviceid;
                let bytes: Vec<u8> = conn.xinput_xi_query_pointer(root, pointer)?.reply()?.buttons.iter().flat_map(|b| b.to_le_bytes()).collect();
                is_set(&bytes, b.into())
            }
        })
    };
    let mut held = false;
    let mut fd = libc::pollfd { fd: conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
    while !stop.load(Ordering::Relaxed) {
        while let Some(event) = conn.poll_for_event()? {
            held = match event {
                Event::XinputRawKeyPress(e) if key(e.detail) => true,
                Event::XinputRawKeyRelease(e) if key(e.detail) => false,
                Event::XinputRawButtonPress(e) if button.map(u32::from) == Some(e.detail) => true,
                Event::XinputRawButtonRelease(e) if button.map(u32::from) == Some(e.detail) => false,
                _ => continue,
            };
            state.set(Seen::X11, held);
        }
        unsafe { libc::poll(&mut fd, 1, LOOK_MS) };
        // XWayland sends no release when its window is left with the key held.
        // Events that come with the answer are read before the next wait.
        if held && !still_held()? {
            held = false;
            state.set(Seen::X11, false);
        }
    }
    Ok(())
}

/// The key numbers of X11 are those of Linux, 8 higher.
fn number(code: u8) -> u32 {
    u32::from(code) + 8
}

/// Whether the bit of a key or button is set in the server's list.
fn is_set(list: &[u8], n: u32) -> bool {
    list.get(n as usize / 8).is_some_and(|b| b >> (n % 8) & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bit_of_a_key_is_found() {
        let mut keys = [0u8; 32];
        keys[9] = 0b1000; // F9 is 67 on Linux and 75 here
        assert!(is_set(&keys, number(67)));
        assert!(!is_set(&keys, number(66)) && !is_set(&keys, number(68)) && !is_set(&[], 9));
    }
}
