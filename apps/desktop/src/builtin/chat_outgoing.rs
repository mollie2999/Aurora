//! A picture on its way into a chat. Chosen, pasted or dropped, it waits over the
//! field of the chat it was meant for, and goes to Steam after a click on
//! "Upload", or with Enter: the button has the keyboard once the picture is seen.
//! Sizes and colors come from the files of the Steam client.

use super::chat_image_picker::IMAGE_EXTENSIONS;
use super::community::Sender;
use crate::steam::glyphs;
use client::{ChatPicture, ChatRecipient, ChatUpload, Command, State};
use egui::{Align, Align2, Color32, ColorImage, Context, CornerRadius, CursorIcon, Id, Pos2, Rect, Role, Sense, Shadow, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2};
use i18n::t;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use ui::steam_style::{self as s, hex};
use ui::{Theme, widgets as w};

/// The picture is shown at most this large.
const PREVIEW: Vec2 = vec2(250.0, 200.0);

/// The ground of the panel in Steam's look.
const GROUND: Color32 = hex(0x2c3036);

/// Where the picture comes from.
pub enum From {
    File(PathBuf),
    LastScreenshot,
    Clipboard(Arc<ColorImage>),
}

/// What is known of the picture.
enum Look {
    Reading,
    Ready(ChatPicture, ColorImage),
    /// Its preview is on the graphics card.
    Shown(ChatPicture, TextureHandle),
    Wrong(String),
}

/// The picture that waits in a chat. The next one takes its place.
#[derive(Clone)]
struct Outgoing {
    look: Arc<Mutex<Look>>,
    spoiler: bool,
    /// Somebody agreed to send it before it was read.
    agreed: bool,
    /// The number of the upload, and when it was asked for, once it was.
    upload: Option<(u64, f64)>,
}

impl Outgoing {
    fn fate(&self, state: &State, now: f64) -> Option<ChatUpload> {
        let (id, asked) = self.upload?;
        // The client says at once that an upload begins. One of which it knows nothing
        // later belongs to a session that has ended.
        let unknown = || if now - asked < 5.0 { ChatUpload::Running } else { ChatUpload::Failed("Couldn't confirm the attachment with Steam Chat.".into()) };
        Some(state.chat_uploads.get(&id).cloned().unwrap_or_else(unknown))
    }

    /// Gives up the panel. An upload that runs goes on, see [`ended`].
    fn leave(&self, state: &State, now: f64) {
        if let (Some((id, _)), Some(ChatUpload::Running), Look::Shown(picture, _)) = (self.upload, self.fate(state, now), &*self.look.lock().unwrap()) {
            UNSEEN.lock().unwrap().insert(id, picture.name.clone());
        }
    }
}

/// The names of the pictures that are on their way without a panel.
static UNSEEN: LazyLock<Mutex<HashMap<u64, String>>> = LazyLock::new(Default::default);

/// An upload has ended. Returns the name of its picture if no panel tells of it.
pub fn ended(id: u64) -> Option<String> {
    UNSEEN.lock().unwrap().remove(&id)
}

/// Each account has its own, so that nothing chosen in one goes out from another.
fn key(state: &State, to: ChatRecipient) -> Id {
    Id::unique(("chat-outgoing", state.steam_id, to))
}

/// The bytes that go to Steam, and a small copy to look at.
fn read(from: From, me: u64) -> Result<(ChatPicture, ColorImage), String> {
    let picture = match from {
        From::File(path) => ChatPicture::open(&path)?,
        From::LastScreenshot => ChatPicture::last_screenshot(local::find_steam_root().as_deref(), me)?,
        From::Clipboard(image) => {
            let [wide, high] = image.size.map(|n| n as u32);
            let pixels = image.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            let image = image::RgbaImage::from_raw(wide, high, pixels).ok_or("The clipboard holds no picture.")?;
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).map_err(ChatPicture::unreadable)?;
            ChatPicture::new(png.into_inner(), "image.png")?
        }
    };
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&picture.bytes[..])).with_guessed_format().map_err(ChatPicture::unreadable)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let small = reader.decode().map_err(ChatPicture::unreadable)?.thumbnail(2 * PREVIEW.x as u32, 2 * PREVIEW.y as u32).to_rgba8();
    let size = [small.width() as usize, small.height() as usize];
    Ok((picture, ColorImage::from_rgba_unmultiplied(size, small.as_raw())))
}

/// Puts a picture before the chat with `to`. It is read once, here: what the
/// preview shows is what goes to Steam.
pub fn offer(ctx: &Context, state: &State, to: ChatRecipient, from: From) {
    put(ctx, state, to, from, false);
}

/// Sends a picture that was looked at elsewhere. The chat shows how that goes,
/// and has to be opened: it is what sends it.
pub fn send(ctx: &Context, state: &State, to: ChatRecipient, file: PathBuf) {
    put(ctx, state, to, From::File(file), true);
}

fn put(ctx: &Context, state: &State, to: ChatRecipient, from: From, agreed: bool) {
    if let Some(before) = ctx.data(|d| d.get_temp::<Outgoing>(key(state, to))) {
        before.leave(state, ctx.input(|i| i.time));
    }
    let look = Arc::new(Mutex::new(Look::Reading));
    ctx.data_mut(|d| d.insert_temp(key(state, to), Outgoing { look: look.clone(), spoiler: false, agreed, upload: None }));
    let (ctx, window, me) = (ctx.clone(), ctx.viewport_id(), state.steam_id);
    let read = move || {
        *look.lock().unwrap() = read(from, me).map_or_else(Look::Wrong, |(picture, small)| Look::Ready(picture, small));
        ctx.request_repaint_of(window);
    };
    // Large pictures take a moment.
    std::thread::spawn(read);
}

/// Takes a picture that was pasted while the field of this chat had the keyboard,
/// or a file that was dropped on `place`.
pub fn incoming(ui: &Ui, state: &State, to: ChatRecipient, field: Id, place: Rect) {
    let mut found = None;
    if ui.memory(|m| m.has_focus(field)) {
        ui.input_mut(|i| {
            i.events.retain(|event| {
                let egui::Event::PasteImage(image) = event else { return true };
                found = Some(From::Clipboard(image.clone()));
                false
            });
        });
    }
    let dropped = ui.input_mut(|i| if i.pointer.latest_pos().is_none_or(|at| place.contains(at)) { std::mem::take(&mut i.raw.dropped_files) } else { Vec::new() });
    // Any file is taken, so that a wrong one gets an answer.
    found = found.or_else(|| dropped.first().map(|file| From::File(file.path().to_path_buf())));
    if let Some(from) = found {
        offer(ui.ctx(), state, to, from);
        ui.memory_mut(|m| m.request_focus(field));
    }
}

/// A frame over the chat while a file is dragged over the window.
pub fn drop_hint(ui: &Ui, t: &Theme, place: Rect) {
    if ui.input(|i| i.raw.hovered_files.is_empty()) {
        return;
    }
    let (ground, line, words) = if ui::steam(t) { (hex(0x1e2025), s::BLUE, s::TEXT) } else { (t.bg, t.accent, t.text) };
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("chat-drop-hint")));
    p.rect_filled(place, 0, ground.gamma_multiply(0.85));
    p.rect_stroke(place.shrink(4.0), 4, Stroke::new(2.0, line), StrokeKind::Inside);
    s::line(&p, place.center(), Align::Center, t!("Drop a picture to share it"), w::font(16.0), words);
}

/// The extensions of the pictures that Steam's chat takes.
pub fn choose() -> Option<From> {
    rfd::FileDialog::new().add_filter(t!("Images").to_string(), IMAGE_EXTENSIONS).pick_file().map(From::File)
}

/// What was pressed in the panel.
enum Wish {
    Close,
    Send,
}

/// The panel over the `field` with the picture of this chat, if one waits or is on
/// its way. `corner`: its lower left end.
pub fn show(ui: &Ui, t: &Theme, state: &State, client: &impl Sender, to: ChatRecipient, field: Id, corner: Pos2) {
    let key = key(state, to);
    let Some(mut out) = ui.data(|d| d.get_temp::<Outgoing>(key)) else { return };
    let now = ui.input(|i| i.time);
    let fate = out.fate(state, now);
    if fate == Some(ChatUpload::Done) {
        ui.data_mut(|d| d.remove::<Outgoing>(key));
        return;
    }
    let steam = ui::steam(t);
    let ground = if steam { GROUND } else { t.raised };
    let shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(0xab) };
    let mut wish = None;
    let area = egui::Area::new(key.with("panel")).order(egui::Order::Foreground).pivot(Align2::LEFT_BOTTOM).fixed_pos(corner);
    area.show(ui.ctx(), |ui| {
        egui::Frame::new().fill(ground).corner_radius(4).shadow(shadow).inner_margin(8).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(if fate.is_some() { 250.0 } else { 260.0 });
            let mut look = out.look.lock().unwrap();
            let fresh = matches!(*look, Look::Ready(..));
            if let Look::Ready(picture, small) = &*look {
                let texture = ui.ctx().load_texture("chat-outgoing", small.clone(), TextureOptions::LINEAR);
                *look = Look::Shown(picture.clone(), texture);
            }
            wish = match &fate {
                None => waiting(ui, t, &look, &mut out.spoiler, fresh),
                Some(fate) => under_way(ui, t, &look, fate),
            };
            if out.agreed && matches!(*look, Look::Shown(..)) {
                out.agreed = false;
                wish = Some(Wish::Send);
            }
        });
    });
    if wish.is_some() {
        ui.memory_mut(|m| m.request_focus(field));
    }
    match wish {
        Some(Wish::Close) => {
            out.leave(state, now);
            return ui.data_mut(|d| d.remove::<Outgoing>(key));
        }
        Some(Wish::Send) => {
            if let Look::Shown(picture, _) = &*out.look.lock().unwrap() {
                static NEXT: AtomicU64 = AtomicU64::new(1);
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                out.upload = Some((id, now));
                client.send(Command::SendChatPicture { id, recipient: to, picture: picture.clone(), spoiler: out.spoiler });
            }
        }
        None => {}
    }
    ui.data_mut(|d| d.insert_temp(key, out));
}

/// One line in the middle of the panel, with `aside` left free at both ends.
fn line(ui: &mut Ui, text: &str, color: Color32, aside: f32) {
    let galley = s::cut(ui.painter(), text, w::font(12.0), color, ui.available_width() - 2.0 * aside);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    s::galley(ui.painter(), rect.center(), Align::Center, galley, color);
}

fn paragraph(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(w::text(text, 13.0, color)).wrap());
    ui.add_space(12.0);
}

/// The cross in the upper right corner of the panel.
fn cross(ui: &Ui, top: Pos2, name: &str) -> bool {
    let place = Rect::from_min_size(pos2(top.x + 4.0 - 24.0, top.y - 4.0), Vec2::splat(24.0));
    let resp = ui.interact(place, ui.scope_id().with("cancel"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let ground = if resp.hovered() { hex(0x5c6472) } else { hex(0x434953) };
    ui.painter().rect_filled(place, 3, ground.gamma_multiply(0.9));
    glyphs::paint(ui, place.shrink(6.0), glyphs::CLOSE, Color32::WHITE);
    s::focus(ui, &resp, place, 3);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// The picture with its name, before it is sent. `fresh`: it is seen for the first
/// time, and its button takes the keyboard as in Steam.
fn waiting(ui: &mut Ui, t: &Theme, look: &Look, spoiler: &mut bool, fresh: bool) -> Option<Wish> {
    let color = if ui::steam(t) { hex(0xc1c6cf) } else { t.text };
    let mut wish = None;
    let top = ui.max_rect().right_top();
    match look {
        Look::Reading => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
            ui.put(Rect::from_center_size(rect.center(), Vec2::splat(24.0)), egui::Spinner::new().size(20.0).color(color));
        }
        Look::Ready(..) => {}
        Look::Shown(picture, texture) => {
            let size = texture.size_vec2();
            let real = vec2(picture.size.0 as f32, picture.size.1 as f32);
            let scale = (PREVIEW.x / real.x).min(PREVIEW.y / real.y).min(1.0);
            let shown = (real * scale).max(vec2(1.0, 1.0));
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), shown.y), Sense::hover());
            let rect = Rect::from_center_size(rect.center(), shown);
            ui.painter().add(Shadow { offset: [0, 0], blur: 4, spread: 1, color: Color32::BLACK }.as_shape(rect, 4));
            // The shadow of css is not under the picture, which may be clear in places.
            ui.painter().rect_filled(rect, 4, if ui::steam(t) { GROUND } else { t.raised });
            egui::Image::from_texture(egui::load::SizedTexture::new(texture.id(), size)).corner_radius(4).paint_at(ui, rect);
            line(ui, &format!("'{}'", picture.name), color, 0.0);
        }
        Look::Wrong(why) => {
            ui.add_space(24.0);
            paragraph(ui, &i18n::tr_dyn(why), color);
        }
    }
    if matches!(look, Look::Shown(..)) {
        ui.add_space(5.0);
        let label = t!("Upload|chat");
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let wide = ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), color).size().x + 32.0;
        let mut place = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(row.center(), vec2(wide, 32.0))));
        let button = s::button_sized(&mut place, label, s::Look::Blue, 32.0, 14.0, wide);
        if fresh {
            button.request_focus();
        }
        if button.clicked() {
            wish = Some(Wish::Send);
        }
        ui.add_space(8.0);
        let label = w::text(t!("Tag as Spoiler"), 12.0, color);
        let wide = ui.painter().layout_no_wrap(t!("Tag as Spoiler").to_owned(), w::font(12.0), color).size().x + 21.0;
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - wide) / 2.0).max(0.0));
            s::check_small(ui, spoiler, label);
        });
    }

    if cross(ui, top, t!("Cancel")) {
        wish = Some(Wish::Close);
    }
    wish
}

/// The bar while the picture goes to Steam, or why it did not. The cross hides the
/// bar and leaves the upload alone.
/// shortcut: the bar runs to and fro, because the upload does not tell how far it
/// is. When it sends its bytes in pieces, fill the bar by them.
fn under_way(ui: &mut Ui, t: &Theme, look: &Look, fate: &ChatUpload) -> Option<Wish> {
    let steam = ui::steam(t);
    let color = if steam { hex(0xc1c6cf) } else { t.text };
    let name = if let Look::Shown(picture, _) = look { &picture.name[..] } else { "" };
    let top = ui.max_rect().right_top();
    line(ui, &t!("Uploading: {name}", name = name), color, 22.0);
    let ChatUpload::Failed(why) = fate else {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
        let (hollow, full) = if steam { (hex(0x1b1c20), s::BLUE) } else { (t.surface, t.accent) };
        ui.painter().rect_filled(bar, 2, hollow);
        let at = (ui.input(|i| i.time) * 0.8 % 2.0 - 1.0).abs() as f32;
        let part = Rect::from_min_size(pos2(bar.left() + at * bar.width() * 0.7, bar.top()), vec2(bar.width() * 0.3, bar.height()));
        ui.painter().rect_filled(part, CornerRadius::same(2), full);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        return cross(ui, top, t!("Close")).then_some(Wish::Close);
    };
    paragraph(ui, &i18n::tr_dyn(why), color);
    let mut wish = None;
    ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if s::button_sized(ui, t!("Close"), s::Look::Grey, 32.0, 14.0, 0.0).clicked() {
            wish = Some(Wish::Close);
        }
        if s::button_sized(ui, t!("Retry"), s::Look::Blue, 32.0, 14.0, 0.0).clicked() {
            wish = Some(Wish::Send);
        }
    });
    wish
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Sent(RefCell<Vec<Command>>);
    impl Sender for Sent {
        fn send(&self, cmd: Command) {
            self.0.borrow_mut().push(cmd);
        }
    }

    struct Bench {
        ctx: Context,
        state: State,
        sent: Sent,
        time: std::cell::Cell<f64>,
    }

    const FIELD: &str = "field";
    const FRIEND: ChatRecipient = ChatRecipient::Friend(2);
    const OTHER: ChatRecipient = ChatRecipient::Friend(3);

    impl Bench {
        fn new() -> Self {
            Self { ctx: Context::default(), state: State { steam_id: 1, ..Default::default() }, sent: Sent::default(), time: Default::default() }
        }

        /// A frame of the window with the chat with `to` in front. Returns the texts in it, with their places.
        fn frame(&self, to: ChatRecipient, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(740.0, 650.0)));
            self.time.set(self.time.get() + 0.1);
            let mut out = self.ctx.run_ui(egui::RawInput { screen_rect, time: Some(self.time.get()), events, ..Default::default() }, |ui| {
                let field = Id::unique((FIELD, to));
                incoming(ui, &self.state, to, field, ui.max_rect());
                let edit = ui.put(Rect::from_min_size(pos2(10.0, 600.0), vec2(300.0, 30.0)), egui::TextEdit::singleline(&mut String::new()).id(field));
                if ui.memory(|m| m.focused().is_none()) {
                    edit.request_focus();
                }
                show(ui, &Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::default() }, &self.state, &self.sent, to, field, pos2(16.0, 580.0));
            });
            out.textures_delta.clear();
            fn of(shape: &egui::Shape, all: &mut Vec<(String, Rect)>) {
                match shape {
                    egui::Shape::Text(text) => all.push((text.galley.text().to_owned(), text.visual_bounding_rect())),
                    egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| of(s, all)),
                    _ => {}
                }
            }
            let mut all = Vec::new();
            out.shapes.iter().for_each(|s| of(&s.shape, &mut all));
            all
        }

        /// Frames until the picture was read.
        fn read(&self, to: ChatRecipient) -> Vec<(String, Rect)> {
            for _ in 0..2000 {
                let texts = self.frame(to, vec![]);
                if texts.iter().any(|(text, _)| text == "Upload") {
                    self.frame(to, vec![]);
                    return self.frame(to, vec![]);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("the picture was not read");
        }

        fn click(&self, to: ChatRecipient, at: Pos2) {
            let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)]] {
                self.frame(to, events);
            }
        }
    }

    fn paste() -> egui::Event {
        egui::Event::PasteImage(Arc::new(ColorImage::filled([3, 2], Color32::RED)))
    }

    fn place(texts: &[(String, Rect)], text: &str) -> Pos2 {
        texts.iter().find(|(seen, _)| seen == text).unwrap_or_else(|| panic!("{text}: {texts:?}")).1.center()
    }

    #[test]
    fn a_pasted_picture_stays_with_its_chat_until_it_was_seen() {
        let mut b = Bench::new();
        b.frame(FRIEND, vec![]);
        b.frame(FRIEND, vec![paste()]);
        // Another chat comes to the front before the picture is read.
        b.frame(OTHER, vec![]);
        b.read(FRIEND);
        assert!(!b.frame(OTHER, vec![]).iter().any(|(text, _)| text == "Upload"), "the picture is in the wrong chat");
        assert!(b.sent.0.borrow().is_empty());

        let texts = b.read(FRIEND);
        b.click(FRIEND, place(&texts, "Tag as Spoiler"));
        b.click(FRIEND, place(&texts, "Upload"));
        let sent = b.sent.0.take();
        let [Command::SendChatPicture { id, recipient: FRIEND, picture, spoiler: true }] = &sent[..] else { panic!("{sent:?}") };
        assert_eq!((picture.size, &picture.name[..]), ((3, 2), "image.png"));
        let back = image::load_from_memory(&picture.bytes).unwrap().to_rgba8();
        assert_eq!(back.get_pixel(2, 1).0, [255, 0, 0, 255]);

        // It is on its way, then fails, is tried again, and is gone when it is there.
        assert!(b.frame(FRIEND, vec![]).iter().any(|(text, _)| text == "Uploading: image.png"));
        b.state.chat_uploads.insert(*id, ChatUpload::Failed("Steam is offline.".into()));
        b.frame(FRIEND, vec![]);
        let texts = b.frame(FRIEND, vec![]);
        place(&texts, "Steam is offline.");
        b.click(FRIEND, place(&texts, "Retry"));
        let sent = b.sent.0.take();
        let [Command::SendChatPicture { id: next, .. }] = &sent[..] else { panic!("{sent:?}") };
        assert_ne!(id, next);
        b.state.chat_uploads.insert(*next, ChatUpload::Done);
        assert!(!b.frame(FRIEND, vec![]).iter().any(|(text, _)| text.starts_with("Upload")));
    }

    fn enter() -> Vec<egui::Event> {
        [true, false].map(|pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() }).to_vec()
    }

    #[test]
    fn enter_presses_the_button_under_the_picture() {
        let b = Bench::new();
        b.frame(FRIEND, vec![]);
        b.frame(FRIEND, vec![paste()]);
        // Before the picture is there, the field has the keyboard.
        assert!(b.ctx.memory(|m| m.has_focus(Id::unique((FIELD, FRIEND)))));
        b.read(FRIEND);
        b.frame(FRIEND, enter());
        assert!(matches!(b.sent.0.take()[..], [Command::SendChatPicture { recipient: FRIEND, .. }]));
        assert!(b.ctx.memory(|m| m.has_focus(Id::unique((FIELD, FRIEND)))), "the field has it back");
    }

    #[test]
    fn an_upload_that_the_client_forgot_can_be_left() {
        let mut b = Bench::new();
        b.frame(FRIEND, vec![]);
        b.frame(FRIEND, vec![paste()]);
        b.read(FRIEND);
        b.frame(FRIEND, enter());
        let sent = b.sent.0.take();
        let [Command::SendChatPicture { id, .. }] = &sent[..] else { panic!("{sent:?}") };
        b.state.chat_uploads.insert(*id, ChatUpload::Running);
        b.time.set(b.time.get() + 100.0);
        assert!(!b.frame(FRIEND, vec![]).iter().any(|(text, _)| text == "Retry"));
        // The session ends and another one of the same account begins.
        b.state = State { steam_id: 1, ..Default::default() };
        b.frame(FRIEND, vec![]);
        let texts = b.frame(FRIEND, vec![]);
        place(&texts, "Retry");
        b.click(FRIEND, place(&texts, "Close"));
        assert!(!b.frame(FRIEND, vec![]).iter().any(|(text, _)| text.starts_with("Upload")));
        assert_eq!(ended(*id), None, "the panel has told of it");
    }

    #[test]
    fn a_picture_on_its_way_is_not_forgotten_without_its_panel() {
        for how in ["the cross", "another picture"] {
            let mut b = Bench::new();
            b.frame(FRIEND, vec![]);
            b.frame(FRIEND, vec![paste()]);
            b.read(FRIEND);
            b.frame(FRIEND, enter());
            let sent = b.sent.0.take();
            let [Command::SendChatPicture { id, .. }] = &sent[..] else { panic!("{sent:?}") };
            b.state.chat_uploads.insert(*id, ChatUpload::Running);
            b.frame(FRIEND, vec![]);
            let texts = b.frame(FRIEND, vec![]);
            assert_eq!(ended(*id), None);
            if how == "the cross" {
                let title = texts.iter().find(|(text, _)| text == "Uploading: image.png").unwrap().1;
                // The panel is 250 wide, 16 from the left edge and has a margin of 8.
                b.click(FRIEND, pos2(16.0 + 8.0 + 250.0 - 8.0, title.center().y - 6.0));
                assert!(!b.frame(FRIEND, vec![]).iter().any(|(text, _)| text.starts_with("Upload")));
            } else {
                b.frame(FRIEND, vec![paste()]);
                b.read(FRIEND);
            }
            assert_eq!((ended(*id).as_deref(), ended(*id)), (Some("image.png"), None), "{how}");
        }
    }

    #[test]
    fn another_account_does_not_get_the_picture() {
        let mut b = Bench::new();
        offer(&b.ctx, &b.state, FRIEND, From::Clipboard(Arc::new(ColorImage::filled([3, 2], Color32::RED))));
        b.read(FRIEND);
        b.state.steam_id = 9;
        assert!(!b.frame(FRIEND, vec![]).iter().any(|(text, _)| text == "Upload"));
    }

    #[test]
    fn a_picture_that_was_agreed_to_goes_once() {
        let b = Bench::new();
        put(&b.ctx, &b.state, FRIEND, From::Clipboard(Arc::new(ColorImage::filled([3, 2], Color32::RED))), true);
        for _ in 0..2000 {
            b.frame(FRIEND, vec![]);
            if !b.sent.0.borrow().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        (0..3).for_each(|_| _ = b.frame(FRIEND, vec![]));
        assert!(matches!(b.sent.0.take()[..], [Command::SendChatPicture { recipient: FRIEND, spoiler: false, .. }]));
    }

    #[test]
    fn a_file_that_is_no_picture_cannot_be_sent() {
        let b = Bench::new();
        offer(&b.ctx, &b.state, FRIEND, From::File(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").into()));
        let begin = std::time::Instant::now();
        loop {
            let texts = b.frame(FRIEND, vec![]);
            assert!(!texts.iter().any(|(text, _)| text == "Upload"));
            if texts.iter().any(|(text, _)| text.starts_with("Choose a PNG")) {
                break;
            }
            assert!(begin.elapsed().as_secs() < 20, "{texts:?}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
