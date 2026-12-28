//! Send the keys and the mouse of the controller layout to the game that has
//! the keyboard. What was pressed is remembered so that it can be released.
use crate::{layout, overlay, pads};
use std::{collections::BTreeSet, mem::size_of, thread, time::Duration};
use vdf::controller::engine::{Key, Menu};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC_EX, MOUSE_EVENT_FLAGS,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
        MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
        MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
    },
    WindowsAndMessaging::{GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, SetCursorPos},
};

fn mouse(flags: MOUSE_EVENT_FLAGS, data: u32, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn event(key: Key, down: bool) -> Option<INPUT> {
    match key {
        Key::Key(key) => {
            let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC_EX) };
            let mut flags = KEYBD_EVENT_FLAGS::default();
            if matches!(scan >> 8, 0xe0 | 0xe1) {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            Some(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(key),
                        // Games that read raw input or DirectInput go by the scan code.
                        wScan: (scan & 0xff) as u16,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            })
        }
        Key::Mouse(button) => {
            let (press, release, data) = match button {
                1 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                3 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
                4 | 5 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, u32::from(button - 3)),
                _ => return None,
            };
            Some(mouse(if down { press } else { release }, data, 0, 0))
        }
    }
}

fn send(event: INPUT) -> bool {
    unsafe { SendInput(&[event], size_of::<INPUT>() as i32) == 1 }
}

fn game_has_focus() -> bool {
    let mut foreground_pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut foreground_pid)) };
    foreground_pid == std::process::id() && !overlay::is_open()
}

/// Put the pointer on a place of the game's window, 0 to 1.
fn point_at([x, y]: [f32; 2]) {
    let window = unsafe { GetForegroundWindow() };
    let mut area = RECT::default();
    if unsafe { GetClientRect(window, &mut area) }.is_err() {
        return;
    }
    let mut at = POINT { x: (x * (area.right - 1) as f32) as i32, y: (y * (area.bottom - 1) as f32) as i32 };
    if unsafe { ClientToScreen(window, &mut at) }.as_bool() {
        let _ = unsafe { SetCursorPos(at.x, at.y) };
    }
}

fn on_screen(menu: &Menu) -> overlay::wire::Menu {
    overlay::wire::Menu {
        radial: menu.radial,
        labels: menu.labels,
        selected: menu.selected.map(|n| n as u32),
        at: menu.at,
        place: menu.place,
        scale: menu.scale,
        opacity: menu.opacity,
        items: menu.items.clone(),
    }
}

fn run() {
    let mut held = BTreeSet::<Key>::new();
    let mut rest = [0.0f32; 2];
    let mut had_focus = false;
    let mut menus = Vec::new();
    loop {
        let active = layout::runs() && game_has_focus();
        let out = layout::outbox(active, &mut had_focus, pads::steam_input_pads);
        held.retain(|key| out.held.contains(key) || !event(*key, false).is_some_and(send));
        for key in out.held {
            if !held.contains(&key) && game_has_focus() && event(key, true).is_some_and(send) {
                held.insert(key);
            }
        }
        if let Some(place) = out.cursor {
            point_at(place);
        }
        if out.wheel != 0 {
            send(mouse(MOUSEEVENTF_WHEEL, (out.wheel * 120) as u32, 0, 0));
        }
        let [dx, dy] = std::array::from_fn(|axis| {
            let pixels = out.mouse[axis] + rest[axis];
            rest[axis] = if active { pixels.fract() } else { 0.0 };
            pixels as i32
        });
        if (dx != 0 || dy != 0) && game_has_focus() {
            send(mouse(MOUSEEVENTF_MOVE, 0, dx, dy));
        }
        if out.screenshot {
            overlay::screenshot_key();
        }
        if out.menus != menus {
            menus = out.menus;
            overlay::tell_app(overlay::wire::FromGame::Menus(menus.iter().map(on_screen).collect()));
        }
        thread::sleep(Duration::from_millis(if active { 4 } else { 50 }));
    }
}

pub(crate) fn start() {
    if let Err(error) = thread::Builder::new()
        .name("controller-kbm".into())
        .spawn(run)
    {
        crate::log!("input: could not start controller keyboard and mouse worker: {error}");
    }
}
