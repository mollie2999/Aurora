//! The pictures of Steam's emoticons and stickers, which come by name from
//! Steam's public servers. The usual loaders keep them on disk and ask again for
//! a picture that failed.

use client::State;
use egui::load::{BytesPoll, SizedTexture, TexturePoll};
use egui::{Color32, Context, Image, Rect, RectAlign, Response, Sense, Shadow, Ui, Vec2, pos2, vec2};
use model::chat;
use ui::steam_style as s;
use ui::widgets as w;

/// The most pictures a second of one that moves.
const FPS: f32 = 30.0;

/// What a name stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Emoticon,
    Sticker,
}

impl Kind {
    /// A name as one types it or reads it.
    pub fn label(self, name: &str) -> String {
        if self == Kind::Emoticon { format!(":{name}:") } else { name.to_owned() }
    }
}

/// The picture as it is now, and whether it is still on its way. `shown`: it is
/// on screen, so one that moves goes on.
pub fn texture(ctx: &Context, kind: Kind, name: &str, size: Vec2, large: bool, shown: bool) -> (Option<SizedTexture>, bool) {
    let urls = if kind == Kind::Emoticon { chat::emoticon_urls(name, large) } else { chat::sticker_urls(name) };
    for url in urls {
        match w::moving_texture(ctx, &url, size, shown, FPS) {
            Ok(TexturePoll::Ready { texture }) => return (Some(texture), false),
            Ok(TexturePoll::Pending { .. }) => return (None, true),
            Err(_) => continue,
        }
    }
    (None, false)
}

/// Paints a picture as large as `rect` allows, with its own shape.
pub fn paint(ui: &Ui, rect: Rect, texture: SizedTexture) {
    let size = texture.size.max(Vec2::splat(1.0));
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    Image::new(texture).paint_at(ui, Rect::from_center_size(rect.center(), size * scale));
}

/// The picture in a place of fixed size. Without one the name stands there.
pub fn cell(ui: &Ui, rect: Rect, kind: Kind, name: &str, large: bool, color: Color32) {
    let (picture, pending) = texture(ui.ctx(), kind, name, rect.size(), large, ui.is_rect_visible(rect));
    if let Some(picture) = picture {
        paint(ui, rect, picture);
    } else if !pending {
        let words = s::cut(ui.painter(), &kind.label(name), w::font(10.0), color, rect.width());
        ui.painter().galley(rect.center() - words.size() / 2.0, words, color);
    }
}

/// The game that an emoticon or sticker came with. For one that the account has
/// not, or not from a game it knows, Steam's public description of it is asked, as
/// Steam's client does.
/// shortcut: that of a sticker has the number of the game without its name, so
/// there is no line when the account does not know the game; for all of them ask
/// Steam for the names of the apps.
fn game(ctx: &Context, state: &State, kind: Kind, name: &str) -> Option<String> {
    let owned = state.emoticons.as_ref().map(|e| if kind == Kind::Emoticon { &e.emoticons } else { &e.stickers });
    let app = owned.and_then(|list| list.iter().find(|e| e.name == name)).map(|e| e.app_id);
    if let Some(known) = app.and_then(|id| state.app_name(id)) {
        return Some(known.to_owned());
    }
    // The cache for pictures reads and keeps this file like any other.
    let url = chat::about_url(name, kind == Kind::Sticker, i18n::language().steam_name())?;
    let Ok(BytesPoll::Ready { bytes, .. }) = ctx.try_load_bytes(&url) else { return None };
    let about: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let id = || about["appid"].as_u64().and_then(|id| id.try_into().ok());
    about["app_name"].as_str().or_else(|| state.app_name(id()?)).map(str::to_owned)
}

/// The card that comes up over an emoticon or sticker: the large picture, its
/// name and its game.
pub fn card(resp: Response, state: &State, kind: Kind, name: &str) -> Response {
    let game = resp.contains_pointer().then(|| game(&resp.ctx, state, kind, name)).flatten().unwrap_or_default();
    let size = if kind == Kind::Emoticon { 32.0 } else { 80.0 };
    hint(resp, Vec2::splat(size), &kind.label(name), &game, |ui, rect| cell(ui, rect, kind, name, true, s::TEXT_DIM))
}

/// Steam's dark card with a picture at the left and one or two lines beside it.
pub fn hint(resp: Response, size: Vec2, title: &str, line: &str, picture: impl FnOnce(&Ui, Rect)) -> Response {
    let mut tip = egui::Tooltip::for_enabled(&resp);
    // Its fill keeps it from the look that the other hints get.
    let shadow = Shadow { offset: [0, 5], blur: 15, spread: 0, color: Color32::from_black_alpha(0x66) };
    let frame = egui::Frame::new().fill(s::hex(0x1c1d22)).corner_radius(4).inner_margin(8).shadow(shadow);
    // It stands over what it is about, also at an edge of the window.
    let sides = [RectAlign::TOP_START, RectAlign::TOP_END, RectAlign::BOTTOM, RectAlign::BOTTOM_START, RectAlign::BOTTOM_END];
    tip.popup = tip.popup.frame(frame).align(RectAlign::TOP).align_alternatives(&sides).gap(4.0);
    tip.show(|ui| {
        // The names of three people can be long: they go on in the next line.
        let room = (ui.ctx().content_rect().width() - size.x - 48.0).clamp(80.0, 400.0);
        let first = ui.painter().layout(title.to_owned(), w::font(14.0), s::TEXT, room);
        let second = s::cut(ui.painter(), line, w::font(12.0), s::TEXT, 240.0);
        let high = first.size().y + if line.is_empty() { 0.0 } else { 2.0 + second.size().y };
        let wide = (size.x + 8.0 + first.size().x.max(second.size().x)).max(144.0);
        let (rect, _) = ui.allocate_exact_size(vec2(wide, high.max(size.y).max(38.0)), Sense::hover());
        picture(ui, Rect::from_center_size(pos2(rect.left() + size.x / 2.0, rect.center().y), size));
        let at = pos2(rect.left() + size.x + 8.0, rect.center().y - high / 2.0);
        let below = at + vec2(0.0, first.size().y + 2.0);
        ui.painter().galley(at, first, s::TEXT);
        ui.painter().galley(below, second, s::TEXT);
    });
    resp
}

/// A sticker in a message.
pub fn sticker(ui: &mut Ui, state: &State, name: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(150.0), Sense::click());
    cell(ui, rect, Kind::Sticker, name, true, s::TEXT_DIM);
    card(resp, state, Kind::Sticker, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};

    fn context() -> Context {
        let ctx = Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx
    }

    fn frame(ctx: &Context, time: f64, add: impl FnMut(&mut Ui)) {
        let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, add);
        out.textures_delta.clear();
    }

    /// Asks for a picture until it is there.
    fn wait(ctx: &Context, time: f64, kind: Kind, name: &str, large: bool) -> SizedTexture {
        let begin = std::time::Instant::now();
        let mut found = None;
        while found.is_none() {
            frame(ctx, time, |_| {
                let (picture, pending) = texture(ctx, kind, name, Vec2::splat(120.0), large, true);
                assert!(picture.is_some() || pending);
                found = picture;
            });
            assert!(begin.elapsed().as_secs() < 20, "the picture does not get decoded");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        found.unwrap()
    }

    #[test]
    fn a_missing_large_picture_is_replaced_and_what_moves_goes_on_moving() {
        let ctx = context();
        let mut gif = Vec::new();
        let frames = [[255, 0, 0, 255], [0, 0, 255, 255]].map(|color| Frame::from_parts(RgbaImage::from_pixel(2, 2, Rgba(color)), 0, 0, Delay::from_numer_denom_ms(100, 1)));
        GifEncoder::new(&mut gif).encode_frames(frames).unwrap();
        // The large one is not there; the small one has an address without an ending.
        ctx.include_bytes(chat::emoticon_urls("thehorse", false).remove(0), gif);
        let first = wait(&ctx, 0.0, Kind::Emoticon, "thehorse", true);
        assert_eq!(first.size, Vec2::splat(2.0));
        frame(&ctx, 0.12, |_| {
            let next = texture(&ctx, Kind::Emoticon, "thehorse", Vec2::splat(120.0), true, true).0.unwrap();
            assert_ne!(first.id, next.id);
            for name in ["unknown", "../invalid"] {
                assert!(texture(&ctx, Kind::Emoticon, name, Vec2::splat(24.0), false, true) == (None, false));
            }
        });
    }

    #[test]
    fn a_sticker_comes_from_the_other_server_when_the_first_has_none() {
        let ctx = context();
        let mut png = std::io::Cursor::new(Vec::new());
        RgbaImage::from_pixel(4, 4, Rgba([10, 200, 120, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        ctx.include_bytes(chat::sticker_urls("cool_sticker").remove(1), png.into_inner());
        assert_eq!(wait(&ctx, 0.0, Kind::Sticker, "cool_sticker", false).size, Vec2::splat(4.0));
    }

    #[test]
    fn the_game_of_an_emoticon_is_known_or_asked_for() {
        let ctx = context();
        let mut state = State::default();
        let owned = |name: &str, app_id| chat::Owned { name: name.into(), app_id, ..Default::default() };
        state.emoticons = Some(chat::Emoticons { emoticons: vec![owned("ss2heart", 620), owned("steamhappy", 753)], stickers: vec![owned("Dog", 620)], ..Default::default() });
        state.app_names.insert(620, "Portal 2".into());
        for (name, sticker, about) in [("steamhappy", false, r#"{"appid":753,"app_name":"Steam"}"#), ("thehorse", false, r#"{"appid":280640,"app_name":"Dark Shadows"}"#), ("Cake", true, r#"{"appid":620,"item_name":"Cake"}"#), ("Hat", true, r#"{"appid":440,"item_name":"Hat"}"#)] {
            ctx.include_bytes(chat::about_url(name, sticker, "english").unwrap(), about.as_bytes());
        }
        let game = |kind, name| game(&ctx, &state, kind, name);
        for (name, known) in [("ss2heart", Some("Portal 2")), ("steamhappy", Some("Steam")), ("thehorse", Some("Dark Shadows")), ("nobody", None), ("../x", None)] {
            assert_eq!(game(Kind::Emoticon, name).as_deref(), known, "{name}");
        }
        for (name, known) in [("Dog", Some("Portal 2")), ("Cake", Some("Portal 2")), ("Hat", None)] {
            assert_eq!(game(Kind::Sticker, name).as_deref(), known, "{name}");
        }
    }
}
