//! Messages between the in-game overlay (inside the steamclient DLL) and the
//! Aurora app. Shared source: the app includes this file with `#[path]`,
//! like `protocol.rs`. Plain std, no egui: the DLL stays small.
//!
//! Transport: the named pipe `<ipc pipe>-overlay`, one connection per game
//! process, kept open. Under Proton on Linux (Wine's named pipes don't reach
//! Linux programs) it's a loopback TCP connection instead: the IPC address is
//! then `tcp:127.0.0.1:<ipc port>/<overlay port>`. Every message is
//! `u32 length` + `u8 kind` + payload, little-endian.
//!
//! The DLL connects once the game's first frame went through our hook, so a
//! connection means "this game draws the overlay itself". The app then runs
//! the overlay's UI and sends what to draw (egui triangles and textures); the
//! DLL sends back the game's mouse and keyboard while the overlay is open.

use std::io::{self, Read, Write};

/// Pipe name for a game's overlay connection, or `tcp:<host>:<port>` under
/// Proton.
pub fn pipe_name(ipc_pipe: &str) -> String {
    if let Some(rest) = ipc_pipe.strip_prefix("tcp:") {
        if let Some((addr, port)) = rest.split_once('/') {
            let host = addr.rsplit_once(':').map(|(h, _)| h).unwrap_or("127.0.0.1");
            return format!("tcp:{host}:{port}");
        }
    }
    format!("{ipc_pipe}-overlay")
}

/// The steamclient IPC socket address in a `tcp:` IPC value (without the
/// overlay port).
pub fn ipc_addr(tcp: &str) -> &str {
    tcp.split_once('/').map_or(tcp, |(a, _)| a)
}

/// Largest message accepted (a full font atlas fits easily).
pub const MAX_MESSAGE: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Pointer position in back-buffer pixels.
    Move { x: f32, y: f32 },
    /// 0 left, 1 right, 2 middle, 3 back, 4 forward.
    Button { button: u8, down: bool, x: f32, y: f32 },
    /// Wheel, in notches (120 units = 1.0); `y` up is positive.
    Wheel { x: f32, y: f32 },
    /// Windows virtual-key code.
    Key { vk: u32, down: bool, repeat: bool },
    Text(String),
    /// Clipboard text for Ctrl+V.
    Paste(String),
    /// The pointer left the window.
    Leave,
}

/// Modifier bits sent with every input batch.
pub const MOD_SHIFT: u8 = 1;
pub const MOD_CTRL: u8 = 2;
pub const MOD_ALT: u8 = 4;

/// A menu of the controller layout while a finger or a stick is on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub radial: bool,
    /// The names of the entries show, not only the one that is chosen.
    pub labels: bool,
    pub selected: Option<u32>,
    /// Where the finger is, -1 to 1 to the right and up.
    pub at: [f32; 2],
    /// Its middle in hundredths of the screen.
    pub place: [f32; 2],
    pub scale: f32,
    pub opacity: f32,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FromGame {
    /// First message: who we are and the back buffer's size.
    Hello { token: String, pid: u32, width: u32, height: u32 },
    Resize { width: u32, height: u32 },
    /// Shift+Tab (or the game) opened or closed the overlay.
    Opened(bool),
    Input { modifiers: u8, events: Vec<Input> },
    /// Frames the game presented in the last second.
    Fps(u32),
    /// An F12 screenshot was saved (true) or failed.
    Screenshot(bool),
    /// Begin streaming a captured RGB screenshot from `vk_overlay`.
    ScreenshotStart { width: u32, height: u32 },
    /// Raw RGB chunk (fits under the 64 KiB post-hello cap).
    ScreenshotChunk(Vec<u8>),
    /// Finish streaming a captured RGB screenshot.
    ScreenshotEnd,
    /// The menus of the controller layout that are open now.
    Menus(Vec<Menu>),
}

/// One texture change, in egui's terms (`TexturesDelta`).
#[derive(Debug, Clone, PartialEq)]
pub struct TexSet {
    pub id: u64,
    /// `None` replaces the whole texture, else a patch at this pixel.
    pub pos: Option<[u32; 2]>,
    pub size: [u32; 2],
    pub linear: bool,
    /// Premultiplied sRGBA, `size[0] * size[1] * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Triangles with one texture and one clip rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    /// min x, min y, max x, max y, in points.
    pub clip: [f32; 4],
    pub texture: u64,
    /// `VERTEX_SIZE` bytes each: pos.x, pos.y, u, v (f32), then RGBA bytes.
    pub vertices: Vec<u8>,
    pub indices: Vec<u32>,
}

pub const VERTEX_SIZE: usize = 20;

/// Mouse cursor shapes the overlay asks for.
pub mod cursor {
    pub const ARROW: u8 = 0;
    pub const HAND: u8 = 1;
    pub const TEXT: u8 = 2;
    pub const RESIZE_H: u8 = 3;
    pub const RESIZE_V: u8 = 4;
    pub const RESIZE_NWSE: u8 = 5;
    pub const RESIZE_NESW: u8 = 6;
    pub const MOVE: u8 = 7;
    pub const NOT_ALLOWED: u8 = 8;
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToGame {
    /// What to draw from now on. Textures are applied in order, before the
    /// meshes; an empty mesh list draws nothing.
    Frame { pixels_per_point: f32, cursor: u8, set: Vec<TexSet>, free: Vec<u64>, meshes: Vec<Mesh> },
    /// Open or close the overlay (its close button, Esc, the game asking).
    SetOpen(bool),
    /// Live hotkey configuration (modifiers bitmask MOD_* + Windows VK code).
    Config { overlay_mods: u8, overlay_vk: u32, shot_mods: u8, shot_vk: u32 },
    /// Ask the game's hook to capture the next frame as a screenshot.
    TakeScreenshot,
}

const HELLO: u8 = 1;
const RESIZE: u8 = 2;
const OPENED: u8 = 3;
const INPUT: u8 = 4;
const FPS: u8 = 5;
const SCREENSHOT: u8 = 6;
const SCREENSHOT_START: u8 = 7;
const SCREENSHOT_CHUNK: u8 = 8;
const SCREENSHOT_END: u8 = 9;
const FRAME: u8 = 10;
const SET_OPEN: u8 = 11;
const CONFIG: u8 = 12;
const TAKE_SCREENSHOT: u8 = 13;
const MENUS: u8 = 14;

struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
    }
    fn str(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }
}

struct R<'a>(&'a [u8]);

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "bad overlay message")
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(bad());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> io::Result<String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
    fn menu(&mut self) -> io::Result<Menu> {
        let (radial, labels) = (self.u8()? != 0, self.u8()? != 0);
        let selected = Some(self.u32()?).filter(|n| *n != u32::MAX);
        let (at, place) = ([self.f32()?, self.f32()?], [self.f32()?, self.f32()?]);
        let (scale, opacity) = (self.f32()?, self.f32()?);
        let items = 0..self.count(4)?;
        Ok(Menu { radial, labels, selected, at, place, scale, opacity, items: items.map(|_| self.str()).collect::<io::Result<_>>()? })
    }
    /// A count of items at least `min` bytes each (guards huge allocations).
    fn count(&mut self, min: usize) -> io::Result<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min.max(1)) > self.0.len() {
            return Err(bad());
        }
        Ok(n)
    }
}

impl FromGame {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::new());
        match self {
            FromGame::Hello { token, pid, width, height } => {
                w.u8(HELLO);
                w.str(token);
                w.u32(*pid);
                w.u32(*width);
                w.u32(*height);
            }
            FromGame::Resize { width, height } => {
                w.u8(RESIZE);
                w.u32(*width);
                w.u32(*height);
            }
            FromGame::Opened(open) => {
                w.u8(OPENED);
                w.u8(*open as u8);
            }
            FromGame::Input { modifiers, events } => {
                w.u8(INPUT);
                w.u8(*modifiers);
                w.u32(events.len() as u32);
                for e in events {
                    match e {
                        Input::Move { x, y } => {
                            w.u8(0);
                            w.f32(*x);
                            w.f32(*y);
                        }
                        Input::Button { button, down, x, y } => {
                            w.u8(1);
                            w.u8(*button);
                            w.u8(*down as u8);
                            w.f32(*x);
                            w.f32(*y);
                        }
                        Input::Wheel { x, y } => {
                            w.u8(2);
                            w.f32(*x);
                            w.f32(*y);
                        }
                        Input::Key { vk, down, repeat } => {
                            w.u8(3);
                            w.u32(*vk);
                            w.u8(*down as u8);
                            w.u8(*repeat as u8);
                        }
                        Input::Text(s) => {
                            w.u8(4);
                            w.str(s);
                        }
                        Input::Paste(s) => {
                            w.u8(5);
                            w.str(s);
                        }
                        Input::Leave => w.u8(6),
                    }
                }
            }
            FromGame::Fps(n) => {
                w.u8(FPS);
                w.u32(*n);
            }
            FromGame::Screenshot(ok) => {
                w.u8(SCREENSHOT);
                w.u8(*ok as u8);
            }
            FromGame::ScreenshotStart { width, height } => {
                w.u8(SCREENSHOT_START);
                w.u32(*width);
                w.u32(*height);
            }
            FromGame::ScreenshotChunk(bytes) => {
                w.u8(SCREENSHOT_CHUNK);
                w.bytes(bytes);
            }
            FromGame::ScreenshotEnd => {
                w.u8(SCREENSHOT_END);
            }
            FromGame::Menus(menus) => {
                w.u8(MENUS);
                w.u32(menus.len() as u32);
                for m in menus {
                    w.u8(m.radial as u8);
                    w.u8(m.labels as u8);
                    w.u32(m.selected.unwrap_or(u32::MAX));
                    for v in [m.at[0], m.at[1], m.place[0], m.place[1], m.scale, m.opacity] {
                        w.f32(v);
                    }
                    w.u32(m.items.len() as u32);
                    m.items.iter().for_each(|item| w.str(item));
                }
            }
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> io::Result<Self> {
        let mut r = R(b);
        Ok(match r.u8()? {
            HELLO => FromGame::Hello { token: r.str()?, pid: r.u32()?, width: r.u32()?, height: r.u32()? },
            RESIZE => FromGame::Resize { width: r.u32()?, height: r.u32()? },
            OPENED => FromGame::Opened(r.u8()? != 0),
            INPUT => {
                let modifiers = r.u8()?;
                let n = r.count(1)?;
                let mut events = Vec::with_capacity(n);
                for _ in 0..n {
                    events.push(match r.u8()? {
                        0 => Input::Move { x: r.f32()?, y: r.f32()? },
                        1 => Input::Button { button: r.u8()?, down: r.u8()? != 0, x: r.f32()?, y: r.f32()? },
                        2 => Input::Wheel { x: r.f32()?, y: r.f32()? },
                        3 => Input::Key { vk: r.u32()?, down: r.u8()? != 0, repeat: r.u8()? != 0 },
                        4 => Input::Text(r.str()?),
                        5 => Input::Paste(r.str()?),
                        6 => Input::Leave,
                        _ => return Err(bad()),
                    });
                }
                FromGame::Input { modifiers, events }
            }
            FPS => FromGame::Fps(r.u32()?),
            SCREENSHOT => FromGame::Screenshot(r.u8()? != 0),
            SCREENSHOT_START => {
                let width = r.u32()?;
                let height = r.u32()?;
                if width == 0 || height == 0 {
                    return Err(bad());
                }
                FromGame::ScreenshotStart { width, height }
            }
            SCREENSHOT_CHUNK => FromGame::ScreenshotChunk(r.bytes()?.to_vec()),
            SCREENSHOT_END => FromGame::ScreenshotEnd,
            MENUS => {
                // 34 bytes: a menu without entries.
                let menus = 0..r.count(34)?;
                FromGame::Menus(menus.map(|_| r.menu()).collect::<io::Result<_>>()?)
            }
            _ => return Err(bad()),
        })
    }
}

impl ToGame {
    pub fn encode(&self) -> Vec<u8> {
        let capacity = match self {
            ToGame::Frame { set, free, meshes, .. } => {
                let textures: usize = set.iter().map(|t| 22 + 8 * usize::from(t.pos.is_some()) + t.rgba.len()).sum();
                let geometry: usize = meshes.iter().map(|m| 32 + m.vertices.len() + 4 * m.indices.len()).sum();
                18 + textures + free.len() * 8 + geometry
            }
            ToGame::SetOpen(_) => 2,
            ToGame::Config { .. } => 11,
            ToGame::TakeScreenshot => 1,
        };
        let mut w = W(Vec::with_capacity(capacity));
        match self {
            ToGame::Frame { pixels_per_point, cursor, set, free, meshes } => {
                w.u8(FRAME);
                w.f32(*pixels_per_point);
                w.u8(*cursor);
                w.u32(set.len() as u32);
                for t in set {
                    w.u64(t.id);
                    match t.pos {
                        Some([x, y]) => {
                            w.u8(1);
                            w.u32(x);
                            w.u32(y);
                        }
                        None => w.u8(0),
                    }
                    w.u32(t.size[0]);
                    w.u32(t.size[1]);
                    w.u8(t.linear as u8);
                    w.bytes(&t.rgba);
                }
                w.u32(free.len() as u32);
                for f in free {
                    w.u64(*f);
                }
                w.u32(meshes.len() as u32);
                for m in meshes {
                    for c in m.clip {
                        w.f32(c);
                    }
                    w.u64(m.texture);
                    w.bytes(&m.vertices);
                    w.u32(m.indices.len() as u32);
                    for i in &m.indices {
                        w.u32(*i);
                    }
                }
            }
            ToGame::SetOpen(open) => {
                w.u8(SET_OPEN);
                w.u8(*open as u8);
            }
            ToGame::Config { overlay_mods, overlay_vk, shot_mods, shot_vk } => {
                w.u8(CONFIG);
                w.u8(*overlay_mods);
                w.u32(*overlay_vk);
                w.u8(*shot_mods);
                w.u32(*shot_vk);
            }
            ToGame::TakeScreenshot => {
                w.u8(TAKE_SCREENSHOT);
            }
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> io::Result<Self> {
        let mut r = R(b);
        Ok(match r.u8()? {
            FRAME => {
                let pixels_per_point = r.f32()?;
                let cursor = r.u8()?;
                let n = r.count(8 + 1 + 8 + 1 + 4)?;
                let mut set = Vec::with_capacity(n);
                for _ in 0..n {
                    let id = r.u64()?;
                    let pos = if r.u8()? != 0 { Some([r.u32()?, r.u32()?]) } else { None };
                    let size = [r.u32()?, r.u32()?];
                    let linear = r.u8()? != 0;
                    let rgba = r.bytes()?.to_vec();
                    let expected = (size[0] as u64)
                        .checked_mul(size[1] as u64)
                        .and_then(|px| px.checked_mul(4))
                        .ok_or_else(bad)?;
                    if rgba.len() as u64 != expected {
                        return Err(bad());
                    }
                    set.push(TexSet { id, pos, size, linear, rgba });
                }
                let n = r.count(8)?;
                let mut free = Vec::with_capacity(n);
                for _ in 0..n {
                    free.push(r.u64()?);
                }
                let n = r.count(16 + 8 + 8)?;
                let mut meshes = Vec::with_capacity(n);
                for _ in 0..n {
                    let clip = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                    let texture = r.u64()?;
                    let vertices = r.bytes()?.to_vec();
                    if vertices.len() % VERTEX_SIZE != 0 {
                        return Err(bad());
                    }
                    let k = r.count(4)?;
                    let raw = r.take(k * 4)?;
                    let indices = raw.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                    meshes.push(Mesh { clip, texture, vertices, indices });
                }
                ToGame::Frame { pixels_per_point, cursor, set, free, meshes }
            }
            SET_OPEN => ToGame::SetOpen(r.u8()? != 0),
            CONFIG => ToGame::Config {
                overlay_mods: r.u8()?,
                overlay_vk: r.u32()?,
                shot_mods: r.u8()?,
                shot_vk: r.u32()?,
            },
            TAKE_SCREENSHOT => ToGame::TakeScreenshot,
            _ => return Err(bad()),
        })
    }
}

/// Write one message (length prefix + body).
pub fn write_message(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf)?;
    w.flush()
}

/// Read one message body.
pub fn read_message(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n == 0 || n > MAX_MESSAGE {
        return Err(bad());
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    #[test]
    fn overlay_address_under_proton() {
        assert_eq!(super::pipe_name(r"\\.\pipe\steaminrust-1-ab"), r"\\.\pipe\steaminrust-1-ab-overlay");
        assert_eq!(super::pipe_name("tcp:127.0.0.1:4000/4001"), "tcp:127.0.0.1:4001");
        assert_eq!(super::ipc_addr("127.0.0.1:4000/4001"), "127.0.0.1:4000");
        assert_eq!(super::ipc_addr("127.0.0.1:4000"), "127.0.0.1:4000");
    }

    use super::*;

    #[test]
    fn round_trips() {
        let msgs = [
            FromGame::Hello { token: "abc".into(), pid: 7, width: 1920, height: 1080 },
            FromGame::Resize { width: 1, height: 2 },
            FromGame::Opened(true),
            FromGame::Fps(144),
            FromGame::Screenshot(true),
            FromGame::ScreenshotStart { width: 2, height: 1 },
            FromGame::ScreenshotChunk(vec![1, 2, 3, 4, 5, 6]),
            FromGame::ScreenshotEnd,
            FromGame::Menus(vec![
                Menu { radial: true, labels: true, selected: Some(2), at: [0.5, -1.0], place: [50.0, 60.0], scale: 1.0, opacity: 0.9, items: vec!["Map".into(), String::new()] },
                Menu { radial: false, labels: false, selected: None, at: [0.0; 2], place: [1.0, 2.0], scale: 2.0, opacity: 0.5, items: vec![] },
            ]),
            FromGame::Menus(vec![]),
            FromGame::Input {
                modifiers: MOD_SHIFT | MOD_CTRL,
                events: vec![
                    Input::Move { x: 1.5, y: 2.5 },
                    Input::Button { button: 1, down: true, x: 3.0, y: 4.0 },
                    Input::Wheel { x: 0.0, y: -1.0 },
                    Input::Key { vk: 0x41, down: false, repeat: true },
                    Input::Text("привет".into()),
                    Input::Paste("x".into()),
                    Input::Leave,
                ],
            },
        ];
        for m in msgs {
            assert_eq!(FromGame::decode(&m.encode()).unwrap(), m);
        }
        let frame = ToGame::Frame {
            pixels_per_point: 1.25,
            cursor: cursor::TEXT,
            set: vec![TexSet { id: 3, pos: Some([4, 5]), size: [1, 2], linear: true, rgba: vec![1; 8] }],
            free: vec![9],
            meshes: vec![Mesh { clip: [0.0, 0.0, 10.0, 10.0], texture: 3, vertices: vec![0; VERTEX_SIZE * 3], indices: vec![0, 1, 2] }],
        };
        assert_eq!(ToGame::decode(&frame.encode()).unwrap(), frame);
        assert_eq!(ToGame::decode(&ToGame::SetOpen(false).encode()).unwrap(), ToGame::SetOpen(false));
        let cfg = ToGame::Config { overlay_mods: MOD_SHIFT, overlay_vk: 0x09, shot_mods: 0, shot_vk: 0x7B };
        assert_eq!(ToGame::decode(&cfg.encode()).unwrap(), cfg);
        assert_eq!(ToGame::decode(&ToGame::TakeScreenshot.encode()).unwrap(), ToGame::TakeScreenshot);
        let mut pipe = Vec::new();
        write_message(&mut pipe, &frame.encode()).unwrap();
        assert_eq!(ToGame::decode(&read_message(&mut &pipe[..]).unwrap()).unwrap(), frame);
    }

    #[test]
    fn rejects_garbage() {
        assert!(ToGame::decode(&[FRAME, 0, 0]).is_err());
        assert!(FromGame::decode(&[INPUT, 0, 255, 255, 255, 255]).is_err());
        assert!(FromGame::decode(&[SCREENSHOT_START, 0, 0, 0, 0, 10, 0, 0, 0]).is_err());
        assert!(read_message(&mut &[0u8, 0, 0, 0][..]).is_err());
    }
}
