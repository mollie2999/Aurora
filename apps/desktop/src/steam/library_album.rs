//! The page of a soundtrack: its cover and what is known of it at the left,
//! the tracks at the right, and the player over the bottom once it is installed.

use super::game::Primary;
use super::*;
use crate::music::{self, Player, Track, player};
use crate::steam::{glyphs, music as controls};
use egui::{Mesh, Role, Vec2, WidgetInfo, vec2};
use ui::steam_style::{self as s, Look, hex};

const EDGE: f32 = 24.0;
/// What the player takes at the bottom of an installed album.
const PLAYER: f32 = 145.0;
const ROW: f32 = 25.0;
const DISC: f32 = 34.0;
const SOFT: Color32 = Color32::from_rgba_premultiplied(0xb3, 0xb3, 0xb3, 0xb3);
const GREY: Color32 = hex(0x8a8a8a);

/// What the page remembers.
#[derive(Default)]
pub(super) struct State {
    /// The picture on show, of those beside the cover.
    picture: Option<usize>,
}

struct Shown<'a> {
    id: AppId,
    app: &'a model::OwnedApp,
    installed: Option<&'a InstalledGame>,
    parent: Option<&'a model::OwnedApp>,
    tracks: Vec<Track>,
}

/// The ground: lit at the top left and nearly black at the other end.
fn ground(p: &egui::Painter, area: Rect) {
    p.add(s::shaded(area, 16, 16, 0.0, |at| {
        let d = ((at - area.min) / (area.size() * vec2(0.73, 0.81))).length();
        w::mix(hex(0x24282f), Color32::BLACK, ((d - 0.86) / 1.1).clamp(0.0, 1.0))
    }));
}

/// The cover behind everything, soft and pale, side by side until 1200 points
/// are full. Every second one is turned around, so that no edge shows: Steam
/// blurs over it. Steam makes the colors five times as strong first, which a
/// texture does not allow.
fn glow(ui: &Ui, area: Rect, urls: &[String]) {
    const WIDE: f32 = 1200.0;
    const STEPS: u32 = 12;
    let side = area.height().clamp(1.0, WIDE);
    let Some(soft) = urls.iter().find_map(|url| w::blurred_texture(ui, url, Vec2::splat(300.0))) else { return };
    let mut mesh = Mesh::with_texture(soft.id);
    for copy in 0..(WIDE / side).ceil() as u32 {
        let first = mesh.vertices.len() as u32;
        for i in 0..=STEPS {
            for j in 0..=STEPS {
                let part = vec2(i as f32, j as f32) / STEPS as f32;
                let at = vec2(copy as f32 + part.x, part.y) * side;
                let d = (at / vec2(WIDE, side) / vec2(0.53, 0.61)).length();
                let shown = 1.0 - ((d - 0.56) / 1.1).clamp(0.0, 1.0);
                let uv = pos2(if copy % 2 == 0 { part.x } else { 1.0 - part.x }, part.y);
                mesh.vertices.push(egui::epaint::Vertex { pos: area.min + at, uv, color: Color32::WHITE.gamma_multiply(0.15 * shown) });
                if i < STEPS && j < STEPS {
                    let a = first + i * (STEPS + 1) + j;
                    let b = a + STEPS + 1;
                    mesh.add_triangle(a, a + 1, b);
                    mesh.add_triangle(b, a + 1, b + 1);
                }
            }
        }
    }
    ui.painter().with_clip_rect(area).add(mesh);
}

fn caps(ui: &mut Ui, text: &str, color: Color32) {
    let format = egui::TextFormat { extra_letter_spacing: 0.5, line_height: Some(22.0), ..egui::TextFormat::simple(w::font_bold(12.0), color) };
    ui.label(egui::text::LayoutJob::single_section(text.trim().to_uppercase(), format));
}

impl Library {
    /// Play an installed album from its first track on. Only the Steam interface
    /// has the player: the other themes open the folder.
    pub(in crate::builtin::library) fn play_album(&mut self, ctx: &mut Ctx, id: AppId, dir: &std::path::Path) {
        if !ui::steam(ctx.theme) {
            return local::open_folder(dir);
        }
        let (Some(egui), Some(app)) = (self.egui.clone(), ctx.state.apps.as_ref().and_then(|a| a.get(&id))) else { return };
        player().album(id, dir, app.album.as_ref(), &egui);
        begin(&egui, ctx, id, 0);
    }

    /// `false`: not a soundtrack, or one that only another program knows.
    pub(super) fn steam_album_page(&mut self, id: AppId, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let apps = ctx.state.apps.as_ref();
        let Some(app) = apps.and_then(|a| a.get(&id)).filter(|_| is_album(ctx, id)).cloned() else { return false };
        let parent = app.parent.and_then(|p| apps?.get(&p)).cloned();
        let installed = ctx.local.games.iter().find(|g| g.app_id == id).cloned();
        let found = installed.as_ref().and_then(|g| player().album(id, &g.install_dir, app.album.as_ref(), ui.ctx()));
        // Before the files are looked at, and without any, Steam's own list.
        let tracks = found.filter(|t| !t.is_empty()).map(|t| t.to_vec()).unwrap_or_else(|| {
            app.album.iter().flat_map(|a| &a.tracks).map(|t| Track { disc: t.disc, number: t.number, name: t.name.clone(), seconds: t.seconds.into(), file: None }).collect()
        });
        let shown = Shown { id, app: &app, installed: installed.as_ref(), parent: parent.as_ref(), tracks };

        let area = ui.available_rect_before_wrap();
        ground(ui.painter(), area);
        glow(ui, area, &controls::covers(id, app.album.as_ref()));
        s::library_scroll_bar(ui);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let below = if shown.installed.is_some() { PLAYER } else { 0.0 };
        let body = Rect::from_min_max(area.min + Vec2::splat(EDGE), area.max - vec2(EDGE, EDGE + below));
        let left = body.with_max_x(body.left() + (0.4 * body.width()).min(580.0));
        let right = body.with_min_x(left.right() + EDGE);
        let primary = self.steam_primary(ctx, id);
        ui.scope_builder(egui::UiBuilder::new().max_rect(left).id_salt("about"), |ui| self.steam_album_about(ui, ctx, &shown, &primary));
        ui.scope_builder(egui::UiBuilder::new().max_rect(right).id_salt("tracks"), |ui| {
            if let Some(track) = track_list(ui, right, &shown, &player()) {
                begin(ui.ctx(), ctx, id, track);
            }
        });
        if shown.installed.is_some() {
            let wide = (area.width() - 2.0 * EDGE).clamp(200.0, 600.0);
            let place = Rect::from_min_size(pos2(area.center().x - wide / 2.0, area.bottom() - 8.0 - PLAYER), vec2(wide, PLAYER));
            if floating(ui, place, id, &mut player()) {
                begin(ui.ctx(), ctx, id, 0);
            }
        }
        self.steam_album_pictures(ui, &shown);
        ui.advance_cursor_after_rect(area);
        true
    }

    /// The cover with names and length, and what can be done with the album.
    fn steam_album_about(&mut self, ui: &mut Ui, ctx: &mut Ctx, shown: &Shown, primary: &Primary) {
        egui::ScrollArea::vertical().id_salt(("album", shown.id)).auto_shrink([false, false]).show(ui, |ui| {
            let width = ui.available_width();
            let (cover, _) = ui.allocate_exact_size(Vec2::splat(width), Sense::hover());
            let urls = controls::covers(shown.id, shown.app.album.as_ref());
            let shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(0x80) };
            ui.painter().add(shadow.as_shape(cover, CornerRadius::ZERO));
            if !w::paint_cover_first(ui, cover, &urls.iter().map(String::as_str).collect::<Vec<_>>(), CornerRadius::ZERO) {
                ui.painter().rect_filled(cover, CornerRadius::ZERO, hex(0x23262e));
                glyphs::paint(ui, Rect::from_center_size(cover.center(), Vec2::splat(64.0)), glyphs::NOTE, s::MENU);
            }
            ui.add_space(24.0);
            ui.label(egui::RichText::new(&shown.app.name).font(w::font_bold(22.0)).line_height(Some(28.0)).color(Color32::WHITE));
            if let Some(artist) = shown.app.album.as_ref().map(|a| a.artist.trim()).filter(|a| !a.is_empty()) {
                ui.label(egui::RichText::new(artist).font(s::font_light(18.0)).color(SOFT));
            }
            ui.add_space(4.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                if let Some(parent) = shown.parent {
                    ui.vertical(|ui| {
                        caps(ui, &t!("Soundtrack for {name}", name = ""), SOFT);
                        if parent_link(ui, parent) {
                            ctx.navigate("library", Some(parent.app_id.to_string()));
                        }
                    });
                }
                if !shown.tracks.is_empty() {
                    ui.vertical(|ui| {
                        caps(ui, t!("Total Length"), hex(0xb8bcbf));
                        let seconds = shown.tracks.iter().map(|t| t.seconds).sum();
                        let text = format!("{} / {}", t!("{n} Tracks", n = shown.tracks.len()), controls::length(seconds));
                        ui.label(egui::RichText::new(text).font(w::font(14.0)).line_height(Some(20.0)).color(SOFT));
                    });
                }
            });
            ui.add_space(24.0);
            let plays = shown.installed.is_some() && matches!(self.main_action(ctx, shown.id), MainAction::Play | MainAction::Running);
            if plays {
                if s::button_sized(ui, t!("Browse local files|steam"), Look::Grey, 32.0, 14.0, width).clicked() {
                    self.menu_request = Some((shown.id, MenuAct::Browse));
                }
            } else {
                let label = if matches!(self.main_action(ctx, shown.id), MainAction::Install) { t!("Download Album") } else { primary.label };
                let button = ui.add_enabled_ui(!primary.dead, |ui| s::button_sized(ui, label, Look::Blue, 32.0, 14.0, width)).inner;
                if button.clicked() {
                    self.steam_press(ctx, shown.id);
                }
            }
            ui.add_space(4.0);
            if shown.app.album.as_ref().is_some_and(|a| !a.pictures.is_empty())
                && s::button_sized(ui, t!("View Additional Artwork"), Look::Grey, 32.0, 14.0, width).clicked()
            {
                self.steam.album.picture = Some(0);
            }
        });
    }

    /// The other pictures of the album, one at a time. A click leads to the next one.
    fn steam_album_pictures(&mut self, ui: &Ui, shown: &Shown) {
        let Some(at) = self.steam.album.picture else { return };
        let pictures = shown.app.album.as_ref().map_or(&[][..], |a| &a.pictures);
        let Some(hash) = pictures.get(at) else { return self.steam.album.picture = None };
        let modal = w::modal(ui.ctx(), egui::Id::unique("steam-album-pictures")).show(ui.ctx(), |ui| {
            let window = ui.ctx().content_rect().size() * 0.8;
            let side = (window.y - 100.0).min(window.x).clamp(200.0, 1000.0);
            ui.set_width(side);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
            ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(0x33));
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("Next")));
            if !w::paint_contain(ui, rect, &art::icon(shown.id, hash), Align2::CENTER_CENTER) {
                ui.put(Rect::from_center_size(rect.center(), Vec2::splat(32.0)), egui::Spinner::new());
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.steam.album.picture = Some((at + 1) % pictures.len());
            }
            s::dialog_buttons(ui, &[(t!("Close"), Look::Grey, true)]).is_some()
        });
        if modal.inner || modal.should_close() {
            self.steam.album.picture = None;
        }
    }
}

/// The game that the soundtrack belongs to. True when it was clicked.
fn parent_link(ui: &mut Ui, parent: &model::OwnedApp) -> bool {
    let name = ui.painter().layout_no_wrap(parent.name.clone(), w::font(14.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0 + name.size().x, 20.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, &parent.name));
    let icon = Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), Vec2::splat(18.0));
    let urls: Vec<String> = parent.icon.iter().map(|hash| art::icon(parent.app_id, hash)).chain([art::header(parent.app_id)]).collect();
    w::paint_cover_first(ui, icon, &urls.iter().map(String::as_str).collect::<Vec<_>>(), CornerRadius::same(2));
    s::galley(ui.painter(), pos2(icon.right() + 6.0, rect.center().y), Align::Min, name, if resp.hovered() { Color32::WHITE } else { SOFT });
    s::focus(ui, &resp, rect, 2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Play from this track on, or say why not.
fn begin(egui: &egui::Context, ctx: &mut Ctx, id: AppId, track: usize) {
    if music::available() {
        player().play(id, track, egui);
    } else {
        ctx.toast(t!("This device can't play music from the Steam library at the moment."));
    }
}

/// The tracks by disc. The one that was clicked, by its place in the album.
fn track_list(ui: &mut Ui, area: Rect, shown: &Shown, player: &Player) -> Option<usize> {
    let shadow = egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(0x25) };
    let (tracks, mut clicked) = (&shown.tracks, None);
    if tracks.is_empty() {
        return None;
    }
    let discs = tracks.iter().enumerate().filter(|(i, t)| *i == 0 || t.disc != tracks[i - 1].disc).count();
    let full = tracks.len() as f32 * ROW + discs as f32 * DISC + 40.0;
    let frame = area.with_max_y(area.bottom().min(area.top() + full + 2.0));
    ui.painter().add(shadow.as_shape(frame, CornerRadius::same(2)));
    ui.painter().rect(frame, CornerRadius::same(2), Color32::from_white_alpha(0x05), Stroke::new(1.0, Color32::from_white_alpha(0x0d)), egui::StrokeKind::Inside);
    let present = player.index().filter(|_| player.app == Some(shown.id));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(frame.shrink(1.0)));
    egui::ScrollArea::vertical().id_salt(("album-tracks", shown.id)).auto_shrink([false, false]).show(&mut inner, |ui| {
        for (i, track) in tracks.iter().enumerate() {
            if i == 0 || track.disc != tracks[i - 1].disc {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), DISC), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(0x4d));
                s::line(ui.painter(), pos2(rect.left() + 6.0, rect.center().y), Align::Min, &t!("Disc {n}", n = track.disc), w::font(15.0), Color32::WHITE);
            }
            if track_row(ui, track, present == Some(i), shown.installed.is_some()) {
                clicked = Some(i);
            }
        }
        ui.add_space(40.0);
    });
    clicked
}

fn track_row(ui: &mut Ui, track: &Track, on: bool, playable: bool) -> bool {
    let sense = if playable { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let lit = on || resp.hovered() && playable;
    if lit {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(0x26));
    }
    let (font, side) = if on { (egui::FontId::new(14.0, ui::theme::medium()), Color32::WHITE) } else { (s::font_light(14.0), GREY) };
    let color = if lit { Color32::WHITE } else { Color32::from_white_alpha(0xd5) };
    let (p, y) = (ui.painter(), rect.center().y);
    s::line(p, pos2(rect.left() + 28.0, y), Align::Max, &format!("{}.", track.number), font.clone(), side);
    let end = s::line(p, pos2(rect.right() - 9.0, y), Align::Max, &controls::length(track.seconds), font.clone(), side).left();
    let name = s::cut(p, &track.name, font, color, end - rect.left() - 32.0 - 24.0);
    s::galley(p, pos2(rect.left() + 40.0, y), Align::Min, name, color);
    if !playable {
        return false;
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &track.name));
    s::focus(ui, &resp, rect, 0.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// The player over the bottom of the page. True when this album is to begin.
fn floating(ui: &mut Ui, place: Rect, id: AppId, player: &mut Player) -> bool {
    ui.painter().rect_filled(place, CornerRadius::same(4), Color32::from_black_alpha(0x33));
    let loaded = player.app == Some(id);
    if !loaded {
        return controls::buttons(ui, player, place.center(), false);
    }
    let inner = place.shrink2(vec2(18.0, 0.0));
    let top = place.top() + 11.0;
    let row = |from: f32, height: f32| Rect::from_min_size(pos2(inner.left(), top + from), vec2(inner.width(), height));
    controls::buttons(ui, player, row(0.0, 60.0).center(), true);
    // The volume stands beside the buttons as long as there is room.
    let beside = (inner.width() / 2.0 - 140.0).min(150.0);
    if beside > 70.0 {
        controls::volume(ui, player, Rect::from_center_size(pos2(inner.right() - beside / 2.0, row(0.0, 60.0).center().y), vec2(beside, 28.0)));
    }
    controls::position(ui, player, row(62.0, 24.0));
    let track = player.track().map(|t| t.name.clone()).unwrap_or_default();
    let font = egui::FontId::new(16.0, ui::theme::medium());
    let name = s::cut(ui.painter(), &track, font, SOFT, inner.width() - 32.0);
    let wide = 32.0 + name.size().x;
    let line = Rect::from_center_size(row(90.0, 24.0).center(), vec2(wide, 24.0));
    glyphs::paint(ui, Rect::from_min_size(line.min, Vec2::splat(24.0)).shrink(2.0), glyphs::NOTE, SOFT);
    s::galley(ui.painter(), pos2(line.left() + 32.0, line.center().y), Align::Min, name, SOFT);
    false
}

#[cfg(test)]
mod tests {
    use super::bench::Bench;
    use super::*;

    fn album() -> Bench {
        let mut bench = Bench::new(&[(5, 0, 0), (6, 0, 0)], 1);
        let apps = bench.state.apps.as_mut().unwrap();
        let track = |number, name: &str| model::Track { disc: 1, number, name: name.into(), seconds: 100 };
        let app = apps.get_mut(&5).unwrap();
        (app.kind, app.parent) = ("music".into(), Some(6));
        app.album = Some(model::Album { artist: "Mira".into(), tracks: vec![track(1, "Overture"), track(2, "Salt")], pictures: vec!["0".repeat(40)], ..Default::default() });
        bench
    }

    #[test]
    fn an_album_shows_its_tracks_and_what_is_known_of_it() {
        let mut bench = album();
        let mut page = |bench: &mut Bench| bench.over(vec![], |library, ui, ctx| assert!(library.steam_album_page(5, ui, ctx))).0;
        page(&mut bench);
        let shown = page(&mut bench);
        for text in ["Game 5", "Mira", "SOUNDTRACK FOR", "Game 6", "2 Tracks / 3:20", "Disc 1", "Overture", "2.", "1:40", "Browse local files", "View Additional Artwork"] {
            assert!(shown.has(text), "no {text}");
        }
        // The columns, the space between them and the rows of the tracks.
        let width = bench.size.x - 2.0 * EDGE;
        assert!((shown.text("Disc 1").left() - (EDGE + 0.4 * width + EDGE + 7.0)).abs() < 2.0, "{:?}", shown.text("Disc 1"));
        assert!((shown.text("Salt").center().y - shown.text("Overture").center().y - ROW).abs() < 1.5);

        // Not installed: it can be downloaded, and nothing plays.
        bench.local.games.clear();
        let shown = page(&mut bench);
        assert!(shown.has("Download Album") && !shown.has("Browse local files"));
        // A game keeps its own page.
        bench.over(vec![], |library, ui, ctx| assert!(!library.steam_album_page(6, ui, ctx)));
    }

    #[test]
    fn the_menu_plays_an_album_and_starts_nothing() {
        let mut bench = album();
        bench.library.egui = Some(bench.egui.clone());
        assert_eq!(bench.with(|library, ctx| library.steam_primary(ctx, 5).label), "Play Album");
        bench.sent.clear();
        bench.with(|library, ctx| library.run_main_action(ctx, 5));
        assert!(!bench.sent.iter().any(|c| matches!(c, Command::Launch { .. })), "{:?}", bench.sent);
    }

    #[test]
    fn a_click_on_a_track_names_its_place() {
        let bench = album();
        let app = bench.state.apps.as_ref().unwrap()[&5].clone();
        let tracks = vec![Track { number: 1, name: "Overture".into(), ..Default::default() }, Track { number: 2, name: "Salt".into(), ..Default::default() }];
        let shown = Shown { id: 5, app: &app, installed: bench.local.games.first(), parent: None, tracks };
        let area = Rect::from_min_size(pos2(20.0, 20.0), vec2(500.0, 400.0));
        let at = area.min + vec2(100.0, 1.0 + DISC + 1.5 * ROW);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut clicked = None;
        for events in [vec![], vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), bench.size)), events, ..Default::default() };
            let mut out = bench.egui.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                clicked = clicked.or(track_list(ui, area, &shown, &Player::default()));
            });
            out.textures_delta.clear();
        }
        assert_eq!(clicked, Some(1));
    }
}
