//! The right column of a game's page: one box per subject, in Steam's order.
//! A box without anything to show is left out.

use model::parental::Feature;
use super::*;
use client::game_page::PlayTime;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    /// Games whose review was asked for.
    pub(super) asked: BTreeSet<AppId>,
    /// Games whose Workshop items were asked for, and how many changes there had been then.
    workshop: BTreeSet<(AppId, u32)>,
    /// The game whose note is being written.
    writing: Option<AppId>,
    /// Long groups of friends that were opened.
    opened: BTreeSet<(AppId, Group)>,
}

/// Friends by what they have to do with the game, in the order of the box.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Group {
    Playing,
    Recent,
    Earlier,
    Wishlist,
}

/// Achievements unlocked, and how many there are.
pub(super) fn progress_of(state: &client::State, id: AppId) -> Option<(u32, u32)> {
    let counted = || match state.achievement_list.get(&id) {
        Some(Ok(list)) => Some((list.iter().filter(|a| a.unlocked).count() as u32, list.len() as u32)),
        _ => None,
    };
    state.achievements.get(&id).copied().or_else(counted).filter(|(_, all)| *all > 0)
}

/// What stands at the bottom of a box: a link at the left and one at the right.
#[derive(Default)]
struct Links<'a> {
    left: &'a str,
    right: &'a str,
}

/// The link that was clicked.
#[derive(PartialEq)]
enum Clicked {
    Left,
    Right,
}

/// A box with its title over it and 36 points under it.
fn boxed(ui: &mut Ui, name: &str, links: Links, add: impl FnOnce(&mut Ui)) -> Option<Clicked> {
    title(ui, name);
    let ground = ui.painter().add(egui::Shape::Noop);
    let mut clicked = None;
    let inner = egui::Frame::new().inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
        if !(links.left.is_empty() && links.right.is_empty()) {
            ui.add_space(8.0);
            // One over the other when they do not fit side by side.
            let wide = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), w::font(13.0), LINK).size().x + 24.0;
            let stacked = !links.left.is_empty() && !links.right.is_empty() && wide(links.left) + wide(links.right) > ui.available_width();
            let last = 27.0 + link_text(ui, links.right).1;
            let (mut row, _) = ui.allocate_exact_size(vec2(ui.available_width(), if stacked { 27.0 + last } else { last }), Sense::hover());
            let upper = row.with_max_y(row.top() + 27.0);
            if !links.left.is_empty() && link(ui, (name, "left"), upper.left_center(), false, links.left, LINK).clicked() {
                clicked = Some(Clicked::Left);
            }
            row.min.y = row.bottom() - last;
            if !links.right.is_empty() && link(ui, (name, "right"), row.right_center(), true, links.right, LINK).clicked() {
                clicked = Some(Clicked::Right);
            }
        }
    });
    let rect = inner.response.rect;
    let shadow = egui::Shadow { offset: [0, 0], blur: 12, spread: 0, color: Color32::from_black_alpha(0x25) };
    ui.painter().set(ground, egui::Shape::Vec(vec![shadow.as_shape(rect, SQUARE).into(), glass(rect, BOX)]));
    ui.add_space(36.0);
    clicked
}

/// A line of 13 points that wraps.
fn words(ui: &mut Ui, text: &str, color: Color32) {
    let at = ui.cursor().min;
    let width = ui.available_width();
    let end = paragraph(ui.painter(), at, width, text, w::font(13.0), 19.0, color, usize::MAX);
    ui.allocate_space(vec2(width, end - at.y));
}

/// The part of a box that is filled up to its edges, painted under what comes next.
fn highlight(ui: &Ui, height: f32) {
    let top = ui.cursor().min - Vec2::splat(10.0);
    let rect = Rect::from_min_size(top, vec2(ui.available_width() + 20.0, height));
    let color = |c: Color32| c.gamma_multiply(0.95);
    w::gradient(ui.painter(), rect, color(hex(0x3b414a)), color(hex(0x2c3138)), true);
}

impl Library {
    pub(super) fn steam_side(&mut self, ui: &mut Ui, game: &Shown, t: &Theme, ctx: &mut Ctx) {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        // As in Steam, a box of a closed part is not there.
        let state = ctx.state;
        let open = |part| !state.closed(part);
        if game.custom.is_none() {
            if ctx.state.online() && open(Feature::Community) && self.steam.game.side.asked.insert(game.id) && !ctx.state.my_reviews.contains_key(&game.id) {
                ctx.send(Command::LoadMyReview { app_id: game.id });
            }
            if open(Feature::Friends) {
                self.steam_friends(ui, game, t, ctx);
            }
            steam_albums(ui, game, ctx);
            if open(Feature::Profile) {
                self.steam_achievements(ui, game, ctx);
            }
        }
        self.steam_notes(ui, game);
        if game.custom.is_none() {
            if open(Feature::Profile) {
                steam_cards(ui, game, ctx);
            }
            self.steam_dlc(ui, game, ctx);
            if open(Feature::Community) {
                self.steam_workshop(ui, game, ctx);
            }
        }
        if open(Feature::Profile) {
            steam_media(ui, game, ctx);
        }
        if game.custom.is_none() && open(Feature::Profile) {
            self.steam_review(ui, game, ctx);
        }
    }

    /// Friends who play the game, who played it lately or before, and who want it.
    fn steam_friends(&mut self, ui: &mut Ui, game: &Shown, t: &Theme, ctx: &mut Ctx) {
        let of = ctx.state.friends_of_game(game.id);
        // Few of the first two leave room for more faces.
        let faces = if of.playing.len() + of.recent.len() < 5 { 6 } else { 2 };
        let groups = [(Group::Playing, of.playing, usize::MAX), (Group::Recent, of.recent, 5), (Group::Earlier, of.earlier, faces), (Group::Wishlist, of.wishlist, 2)];
        if groups.iter().all(|g| g.1.is_empty()) {
            return;
        }
        let opened = &mut self.steam.game.side.opened;
        let mut go = None;
        let all = boxed(ui, t!("Friends who play"), Links { right: t!("View all friends who play"), ..Default::default() }, |ui| {
            for (group, list, rows) in groups.iter().filter(|g| !g.1.is_empty()) {
                let key = (game.id, *group);
                lines(ui, &heading(*group, list.len(), &game.name), hex(0xcacbcd), Align::Min);
                ui.add_space(3.0);
                let in_row = if *group <= Group::Recent { 1 } else { ((ui.available_width() / 36.0) as usize).max(1) };
                let short = list.len().min(rows.saturating_mul(in_row));
                let shown = if opened.contains(&key) { list.len() } else { short };
                for row in list[..shown].chunks(in_row) {
                    if in_row > 1 {
                        go = faces_row(ui, *group, row, t, ctx.state).or(go);
                        continue;
                    }
                    let p = ctx.state.persona(row[0].steam_id);
                    let about = match group {
                        Group::Playing => p.rich_status.clone().unwrap_or_else(|| game.name.clone()),
                        _ => spent(row[0].recent, true),
                    };
                    if person(ui, &p, crate::shell::status_color(t, &p), &about, *group != Group::Playing).clicked() {
                        go = Some(p.steam_id);
                    }
                }
                if short < list.len() && expander(ui, *group, list.len() - short, opened.contains(&key)) && !opened.remove(&key) {
                    opened.insert(key);
                }
                ui.add_space(16.0);
            }
        });
        if all.is_some() {
            crate::links::open_http(&format!("https://steamcommunity.com/my/friendsthatplay/{}", game.id));
        }
        if let Some(id) = go {
            ctx.navigate("profile", Some(id.to_string()));
        }
    }

    fn steam_achievements(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        let Some((got, all)) = progress_of(ctx.state, game.id) else { return };
        let (mine, others) = match ctx.state.achievement_list.get(&game.id) {
            Some(Ok(list)) => model::achievements_by_state(list),
            _ => Default::default(),
        };
        let done = got == all;
        let clicked = boxed(ui, t!("Achievements|steam"), Links { right: t!("View My Achievements"), ..Default::default() }, |ui| {
            let head = if done { t!("No achievements left to unlock! {n}/{all}", n = got, all = all) } else { t!("You've unlocked {n}/{all}", n = got, all = all) };
            let format = |color| egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(w::font(13.0), color) };
            let mut job = egui::text::LayoutJob::single_section(head, format(hex(0xcccccc)));
            job.append(&format!("({}\u{a0}%)", (100.0 * got as f32 / all as f32).round()), 4.0, format(hex(0x888888)));
            job.wrap.max_width = ui.available_width();
            let text = ui.painter().layout_job(job);
            let high = text.size().y;
            highlight(ui, high + 62.0);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high + 52.0), Sense::hover());
            ui.painter().galley(rect.min, text, hex(0xcccccc));
            let mut bar = Rect::from_min_size(rect.min + vec2(0.0, high + 18.0), vec2(rect.width(), 10.0));
            if done {
                glyphs::paint(ui, Rect::from_center_size(bar.left_center() + vec2(10.0, 0.0), Vec2::splat(20.0)), glyphs::BURST, s::BLUE);
                bar.min.x += 29.0;
            }
            let round = CornerRadius::same(5);
            ui.painter().rect_filled(bar, round, hex(0x151619));
            ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * got as f32 / all as f32), round, s::BLUE);

            if let Some(last) = mine.first() {
                ui.add_space(18.0);
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                medal(ui, Rect::from_min_size(row.min, Vec2::splat(48.0)), last);
                let at = row.min + vec2(57.0, 0.0);
                let width = row.right() - at.x;
                let end = paragraph(ui.painter(), at, width, &last.name, s::font_light(14.0), 16.0, white(0xe0), 1);
                paragraph(ui.painter(), pos2(at.x, end), width, &last.description, s::font_light(13.0), 16.0, white(0x80), 2);
                medals(ui, &mine[1..], 8.0);
            }
            if !others.is_empty() {
                ui.add_space(14.0);
                let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(line, SQUARE, Color32::from_rgba_unmultiplied(0x8c, 0x8d, 0x8d, 0x33));
                ui.add_space(8.0);
                words(ui, t!("Locked Achievements"), hex(0x8c8d8d));
                medals(ui, &others, 5.0);
            }
        });
        if clicked.is_some() {
            ctx.navigate("achievements", Some(game.id.to_string()));
        }
    }

    /// The player's own note, written in place.
    fn steam_notes(&mut self, ui: &mut Ui, game: &Shown) {
        let state = &mut self.steam.game.side.writing;
        let mut notes = self.notes.lock().unwrap();
        if let Some(why) = notes.locked(game.id) {
            boxed(ui, t!("Notes|steam"), Links::default(), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(why).font(w::font(13.0)).color(hex(0xcacbcd))).wrap());
            });
            return;
        }
        let note = notes.text(game.id);
        // A note that is emptied keeps its field until the keyboard leaves it.
        if note.is_empty() && *state != Some(game.id) {
            if boxed(ui, t!("Notes|steam"), Links { right: t!("New Note"), ..Default::default() }, |_| {}).is_some() {
                *state = Some(game.id);
                ui.memory_mut(|m| m.request_focus(note_id(game.id)));
            }
            return;
        }
        let mut changed = false;
        boxed(ui, t!("Notes|steam"), Links::default(), |ui| {
            let edit = egui::TextEdit::multiline(note)
                .id(note_id(game.id))
                .font(w::font(13.0))
                .text_color(hex(0xcacbcd))
                .hint_text(t!("Write a note for yourself…"))
                .frame(egui::Frame::NONE)
                .margin(Margin::ZERO)
                .desired_rows(1)
                .desired_width(f32::INFINITY);
            let resp = ui.add(edit).with_edit_menu();
            changed = resp.changed();
            if resp.has_focus() {
                *state = Some(game.id);
            } else if resp.lost_focus() {
                *state = None;
            }
        });
        if changed {
            notes.changed(game.id, ui.ctx());
        }
    }

    fn steam_dlc(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        // Yours, the last bought first. The others are behind the link to the store.
        let list: Vec<_> = ctx.state.game_dlc(game.id).into_iter().filter(|d| d.owned).collect();
        if list.is_empty() {
            return;
        }
        const MOST: usize = 6;
        let off = self.games.get(&game.id).map(|s| s.disabled_dlc.clone()).unwrap_or_default();
        let (mut open, mut all) = (None, false);
        let manage = t!("Manage My {n} DLC", n = list.len());
        let clicked = boxed(ui, t!("DLC|steam"), Links { left: t!("View DLC In Store"), right: &manage }, |ui| {
            // The pictures reach further to the right than the text of a box.
            let wide = (ui.available_width() / 2.0).floor();
            for (n, rect) in tiles(ui, list.len().min(MOST), vec2(wide, (wide * 215.0 / 460.0).round())).into_iter().enumerate() {
                let d = &list[n];
                if n + 1 == MOST && list.len() > MOST {
                    let more = list.len() - n;
                    let resp = spot(ui, "more dlc", rect, &manage);
                    ui.painter().rect(rect, SQUARE, Color32::from_black_alpha(60), Stroke::new(1.0, white(0x30)), egui::StrokeKind::Inside);
                    s::line(ui.painter(), rect.center(), Align::Center, &format!("+{more}"), w::font_bold(14.0), Color32::WHITE);
                    s::focus(ui, &resp, rect, 0);
                    all = resp.clicked();
                    continue;
                }
                let resp = spot(ui, ("dlc", d.app_id), rect, &d.name);
                if !w::paint_cover_first(ui, rect, &[&d.picture, &art::header(game.id)], SQUARE) {
                    ui.painter().rect_filled(rect, SQUARE, s::MENU);
                }
                // The picture of the game stands in for one of its own: say which it is.
                if d.picture.is_empty() || w::image_state(ui, &d.picture) == w::ImageState::Missing {
                    let foot = rect.with_min_y(rect.bottom() - 20.0);
                    ui.painter().rect_filled(foot, SQUARE, Color32::from_black_alpha(190));
                    let name = cut(ui.painter(), &d.name, w::font(12.0), 0.0, foot.width() - 10.0);
                    s::galley(ui.painter(), foot.left_center() + vec2(5.0, 0.0), Align::Min, name, Color32::WHITE);
                }
                if off.contains(&d.app_id) {
                    ui.painter().rect_filled(rect, SQUARE, Color32::from_black_alpha(150));
                } else if game.installed.is_some() {
                    // The corner of what is installed.
                    let corner = [rect.min, rect.min + vec2(34.0, 0.0), rect.min + vec2(0.0, 34.0)];
                    ui.painter().add(egui::Shape::convex_polygon(corner.to_vec(), hex(0xa94fb0), Stroke::NONE));
                    glyphs::paint(ui, Rect::from_min_size(rect.min + vec2(5.0, 4.0), Vec2::splat(11.0)), glyphs::INSTALL, white(0xd0));
                }
                s::focus(ui, &resp, rect, 0);
                if resp.on_hover_text(&d.name).clicked() {
                    open = Some(d.app_id);
                }
            }
        });
        let clicked = if all { Some(Clicked::Right) } else { clicked };
        match (open, clicked) {
            (Some(id), _) => ctx.navigate("store", Some(format!("app:{id}"))),
            (_, Some(Clicked::Left)) => {
                crate::links::open_http(&format!("https://store.steampowered.com/dlc/{}/", game.id));
            }
            (_, Some(Clicked::Right)) => self.props = Some(props::Props { app: game.id, tab: props::PropTab::Dlc, ..Default::default() }),
            _ => {}
        }
    }

    fn steam_workshop(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        let here = game.installed.as_ref().map(local::manage::workshop_items).unwrap_or_default();
        if here.is_empty() && !game.category(&[30]) {
            return;
        }
        let state = ctx.state;
        if state.online() && self.steam.game.side.workshop.insert((game.id, state.subscription_changes)) {
            ctx.send(Command::LoadSubscriptions { app_id: game.id, language: i18n::language().steam_name().into() });
        }
        // As many as the page behind the link has.
        let known = state.subscriptions.get(&game.id);
        let items = match known {
            Some(known) => known.iter().filter(|s| !s.by_game).count(),
            None => {
                let list = local::subscriptions::load(&ctx.local.steam_root, model::account_id(state.steam_id), game.id);
                local::subscriptions::with_installed(list, here.iter().map(|i| i.id)).len()
            }
        };
        let text = match items {
            0 if known.is_none() && state.online() && !state.subscription_errors.contains_key(&game.id) => t!("Loading…").to_owned(),
            0 => t!("You have no Workshop subscriptions.").to_owned(),
            1 => t!("You have {n} Workshop subscription.", n = 1),
            n => t!("You have {n} Workshop subscriptions.", n = n),
        };
        match boxed(ui, t!("Steam Workshop|steam"), Links { left: t!("View My Subscriptions"), right: t!("Visit this Workshop") }, |ui| words(ui, &text, LINK)) {
            Some(Clicked::Left) => self.props = Some(props::Props { app: game.id, tab: props::PropTab::Workshop, ..Default::default() }),
            Some(Clicked::Right) => ctx.navigate("workshop", Some(game.id.to_string())),
            None => {}
        }
    }

    fn steam_review(&mut self, ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
        let Some(Ok(mine)) = ctx.state.my_reviews.get(&game.id) else { return };
        let minutes = game.installed.as_ref().and_then(|g| g.playtime_minutes).unwrap_or(0);
        let write = t!("Write a review for {name}", name = game.name.clone());
        let clicked = match mine {
            Some(r) => boxed(ui, t!("My Review"), Links { right: t!("Edit My Review"), ..Default::default() }, |ui| {
                words(ui, if r.recommended { t!("Recommended|steam") } else { t!("Not Recommended|steam") }, if r.recommended { s::BLUE } else { hex(0xd75a5a) });
                if !r.hours.is_empty() {
                    words(ui, &r.hours, hex(0x888888));
                }
                ui.add_space(6.0);
                let at = ui.cursor().min;
                let end = paragraph(ui.painter(), at, ui.available_width(), &r.text, w::font(13.0), 18.0, hex(0xcccccc), 6);
                ui.allocate_space(vec2(ui.available_width(), end - at.y));
            }),
            // As in Steam, only once it was played.
            None if minutes > 0 => boxed(ui, t!("My Review"), Links { right: &write, ..Default::default() }, |ui| {
                words(ui, &t!("You've played for {time}", time = played(minutes)), hex(0xcccccc));
            }),
            None => return,
        };
        if clicked.is_some() {
            self.reviews = Some(crate::builtin::reviews::ReviewWindow::new(game.id, &game.name, true, true));
        }
    }
}

/// The field of a note. The link "New Note" gives it the keyboard.
fn note_id(game: AppId) -> egui::Id {
    egui::Id::unique(("steam-note", game))
}

/// What stands over a group of friends.
fn heading(group: Group, n: usize, game: &str) -> String {
    match (group, n) {
        (Group::Playing, 1) => t!("{n} friend in this game right now", n = n),
        (Group::Playing, _) => t!("{n} friends in this game right now", n = n),
        (Group::Recent, 1) => t!("{n} friend played it recently", n = n),
        (Group::Recent, _) => t!("{n} friends played it recently", n = n),
        (Group::Earlier, 1) => t!("{n} friend played it before", n = n),
        (Group::Earlier, _) => t!("{n} friends played it before", n = n),
        (Group::Wishlist, 1) => t!("{n} friend wishlisted {game}", n = n, game = game),
        (Group::Wishlist, _) => t!("{n} friends wishlisted {game}", n = n, game = game),
    }
}

/// Play time of a friend, lately or in all.
fn spent(minutes: u32, lately: bool) -> String {
    let hours = number(f64::from(minutes) / 60.0, 1);
    match (minutes >= 120, lately) {
        (true, true) => t!("{n} hrs played recently", n = hours),
        (true, false) => t!("{n} hrs played all time", n = hours),
        (false, true) => t!("{n} mins played recently", n = minutes),
        (false, false) => t!("{n} mins played all time", n = minutes),
    }
}

/// Text of 13 points in lines of 19.5, as the box of the friends has it.
fn lines(ui: &mut Ui, text: &str, color: Color32, align: Align) -> Rect {
    let format = egui::TextFormat { line_height: Some(19.5), ..egui::TextFormat::simple(w::font(13.0), color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = ui.available_width();
    job.halign = align;
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::hover());
    let x = if align == Align::Center { rect.center().x } else { rect.left() };
    ui.painter().galley(pos2(x, rect.top()), galley, color);
    rect
}

/// "Show all recently played (4 more)", or the way back. True when it was clicked.
fn expander(ui: &mut Ui, group: Group, more: usize, open: bool) -> bool {
    let text = match group {
        _ if open => t!("Show Less").to_owned(),
        Group::Playing | Group::Recent => format!("{} {}", t!("Show all recently played"), t!("({n} more)", n = more)),
        Group::Earlier => format!("{} {}", t!("Show all previously played"), t!("({n} more)", n = more)),
        Group::Wishlist => format!("{} {}", t!("Show all wishlisted"), t!("({n} more)", n = more)),
    };
    ui.add_space(3.0);
    let id = ui.scope_id().with(("expand", group as u8));
    let lit = ui.ctx().read_response(id).is_some_and(|r| r.hovered() || r.has_focus());
    let rect = lines(ui, &text, if lit { Color32::WHITE } else { hex(0x878787) }, Align::Center);
    ui.add_space(3.0);
    let resp = spot(ui, ("expand", group as u8), rect, &text);
    s::focus(ui, &resp, rect, 2);
    resp.clicked()
}

/// A row of friends as pictures only. The one that was clicked.
fn faces_row(ui: &mut Ui, group: Group, row: &[PlayTime], t: &Theme, state: &client::State) -> Option<SteamId> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let mut clicked = None;
    for (i, friend) in row.iter().enumerate() {
        let p = state.persona(friend.steam_id);
        let face = Rect::from_min_size(rect.min + vec2(3.0 + 36.0 * i as f32, 2.0), Vec2::splat(31.0));
        let name = p.display_name();
        let resp = spot(ui, ("face", group as u8, friend.steam_id), face, &name);
        s::avatar_in(ui, face, &art::avatar(p.avatar_hash.as_deref()), None);
        if !offline(&p) {
            let line = Rect::from_x_y_ranges(face.x_range(), face.bottom() - 1.5..=face.bottom() + 0.5);
            ui.painter().rect_filled(line, SQUARE, crate::shell::status_color(t, &p));
        }
        s::focus(ui, &resp, face, 0);
        if resp.clicked() {
            clicked = Some(friend.steam_id);
        }
        resp.on_hover_ui(|ui| {
            ui.label(w::text_bold(&name, 13.0, Color32::WHITE));
            if friend.total > 0 {
                ui.label(w::text(spent(friend.total, false), 13.0, hex(0xe0e1e6)));
            }
        });
    }
    clicked
}

pub(super) fn offline(p: &model::Persona) -> bool {
    !p.in_game() && matches!(p.state, model::PersonaState::Offline | model::PersonaState::Invisible)
}

/// The colors of a person: the name, and the line under it.
pub(super) fn tints(p: &model::Persona) -> (Color32, Color32) {
    if p.in_game() {
        (hex(0xe3ffc2), hex(0x91c257))
    } else if offline(p) {
        (hex(0xa0a0a0), hex(0x808080))
    } else {
        (hex(0x6dcff6), hex(0x4c91ac))
    }
}

/// A person with a line under the name, 36 points high. `plain`: the line is
/// not about the person's state and stays grey.
pub(super) fn person(ui: &mut Ui, p: &model::Persona, status: Color32, about: &str, plain: bool) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let name = p.display_name();
    let resp = spot(ui, ("person", p.steam_id), rect.with_max_x(rect.right() - 4.0), &name);
    let k = over(ui, &resp, 0.12);
    let painter = ui.painter();
    painter.rect_filled(resp.rect, SQUARE, Color32::from_rgba_unmultiplied(0x67, 0x89, 0xa1, (0x33 as f32 * k) as u8));
    let (away, (color, soft)) = (offline(p), tints(p));
    s::avatar_in(ui, Rect::from_min_size(rect.min + vec2(3.0, 2.0), Vec2::splat(31.0)), &art::avatar(p.avatar_hash.as_deref()), (!away).then_some(status));
    let (soft, line) = if plain { (hex(0x808080), if away { 26.0 } else { 23.0 }) } else { (soft, 25.0) };
    let room = rect.width() - 46.0;
    s::galley(painter, pos2(rect.left() + 42.0, rect.top() + 10.0), Align::Min, cut(painter, &name, w::font(14.0), 0.0, room), color);
    s::galley(painter, pos2(rect.left() + 42.0, rect.top() + line), Align::Min, cut(painter, about, w::font(12.0), 0.0, room), soft);
    s::focus(ui, &resp, resp.rect, 0);
    resp
}

/// Places for `count` pictures of this size in two columns, 8 points apart.
fn tiles(ui: &mut Ui, count: usize, size: Vec2) -> Vec<Rect> {
    let mut out = Vec::new();
    while out.len() < count {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), size.y), Sense::hover());
        out.push(Rect::from_min_size(row.min, size));
        out.push(Rect::from_min_size(row.min + vec2(size.x + 8.0, 0.0), size));
        ui.add_space(8.0);
    }
    out.truncate(count);
    out
}

/// The soundtracks of the game that are in the library, with their length.
fn steam_albums(ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
    use crate::steam::music;
    let Some(apps) = ctx.state.apps.as_ref() else { return };
    let mut albums: Vec<&model::OwnedApp> = apps.values().filter(|a| a.kind == "music" && a.parent == Some(game.id)).collect();
    if albums.is_empty() {
        return;
    }
    albums.sort_by(|a, b| a.name.cmp(&b.name));
    let mut open = None;
    boxed(ui, t!("Additional Content|steam"), Links { left: "", right: "" }, |ui| {
        for (i, app) in albums.iter().enumerate() {
            if i > 0 {
                ui.add_space(5.0);
            }
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
            let resp = spot(ui, ("album", app.app_id), rect, &app.name);
            if resp.hovered() {
                ui.painter().rect_filled(rect, SQUARE, white(0x11));
            }
            let cover = Rect::from_min_size(rect.min + vec2(0.0, 2.0), Vec2::splat(72.0));
            let urls = music::covers(app.app_id, app.album.as_ref());
            if !w::paint_cover_first(ui, cover, &urls.iter().map(String::as_str).collect::<Vec<_>>(), egui::CornerRadius::same(4)) {
                ui.painter().rect_filled(cover, 4, s::MENU);
            }
            let (p, x, width) = (ui.painter(), cover.right() + 16.0, rect.right() - cover.right() - 16.0);
            let artist = app.album.as_ref().map_or("", |a| a.artist.as_str());
            let tracks = app.album.as_ref().map_or(&[][..], |a| &a.tracks);
            let length = format!("{} / {}", t!("{n} Tracks", n = tracks.len()), music::length(tracks.iter().map(|t| f64::from(t.seconds)).sum()));
            let mut y = cover.top() + 14.0;
            for (text, size, color) in [(app.name.as_str(), 14.0, if resp.hovered() { Color32::WHITE } else { white(0xe0) }), (artist, 14.0, white(0x80)), (if tracks.is_empty() { "" } else { &length }, 13.0, white(0x80))] {
                if !text.is_empty() {
                    s::galley(p, pos2(x, y), Align::Min, s::cut(p, text, s::font_light(size), color, width), color);
                    y += 20.0;
                }
            }
            s::focus(ui, &resp, rect, 0);
            if resp.clicked() {
                open = Some(app.app_id);
            }
        }
    });
    if let Some(id) = open {
        ctx.navigate("library", Some(id.to_string()));
    }
}

/// The trading cards of the game and the badge they make.
fn steam_cards(ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
    let Some(badge) = ctx.state.game_pages.get(&game.id).and_then(|p| p.badge.as_ref()).filter(|b| !b.cards.is_empty()) else { return };
    let name = t!("Trading Cards|steam");
    let top = ui.cursor().min;
    let clicked = boxed(ui, name, Links { right: t!("View My Trading Cards"), ..Default::default() }, |ui| {
        highlight(ui, 72.0);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
        let have = badge.level > 0;
        let picture = Rect::from_min_size(head.min + vec2(3.0, -13.0), Vec2::splat(68.0));
        if badge.icon.is_empty() || !w::paint_cover(ui, picture, &badge.icon, SQUARE) {
            glyphs::paint(ui, picture.shrink(12.0), glyphs::BURST, white(0x40));
        }
        let (title, level) = if have {
            (&badge.name, t!("Level {n}, XP: {xp}", n = badge.level, xp = number(badge.xp.into(), 0)))
        } else {
            (&badge.next_name, t!("{n} XP|steam", n = number(badge.next_xp.into(), 0)))
        };
        let at = head.min + vec2(86.0, 0.0);
        for (text, y, color) in [(title.as_str(), 16.0, 0xcccccc), (level.as_str(), 36.0, 0x888888)] {
            let text = cut(ui.painter(), text, w::font(14.0), 0.0, head.right() - at.x);
            s::galley(ui.painter(), at + vec2(0.0, y), Align::Min, text, hex(color));
        }
        ui.add_space(17.5);
        let (text, color) = match badge.missing() {
            _ if badge.maxed => (t!("Congratulations! Badge at maximum level!").to_owned(), hex(0x47bfff)),
            0 => (t!("The set is complete: level up the badge!").to_owned(), hex(0x47bfff)),
            1 => (t!("{n} trading card still missing", n = 1), hex(0xcacbcd)),
            n => (t!("{n} trading cards still missing", n = n), hex(0xcacbcd)),
        };
        lines(ui, &text, color, Align::Min);
        ui.add_space(9.5);
        let in_row = (((ui.available_width() + 7.0) / 73.0) as usize).max(1);
        for row in badge.cards.chunks(in_row) {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 77.0), Sense::hover());
            for (i, card) in row.iter().enumerate() {
                let place = Rect::from_min_size(rect.min + vec2(73.0 * i as f32, 0.0), vec2(66.0, 77.0));
                if !w::paint_cover(ui, place, &card.image, SQUARE) {
                    ui.painter().rect_filled(place, SQUARE, hex(0x15181d));
                }
                if card.owned == 0 {
                    ui.painter().rect_filled(place, SQUARE, Color32::from_black_alpha(150));
                }
                ui.interact(place, ui.scope_id().with(("card", &card.title)), Sense::hover()).on_hover_text(&card.title);
            }
            ui.add_space(7.0);
        }
        ui.add_space(2.0);
    });
    // The mark behind the title, when that takes one line.
    let width = s::capitals(ui.painter(), name, w::font(14.0), 1.0, TITLE).size().x;
    let mark = Rect::from_center_size(top + vec2(width + 14.0, 10.0), Vec2::splat(16.0));
    if mark.right() <= ui.max_rect().right() {
        question_mark(ui, "about cards", mark, &format!("{}\n\n{}", t!("Playing this game earns you some of its trading cards. Get the rest by trading with friends or on the Steam Community Market."), t!("With a full set of cards you can craft a badge. It raises your Steam level and brings benefits for your profile and account.")));
    }
    if clicked.is_some() {
        ctx.navigate("profile", Some(format!("{}/cards/{}", ctx.state.steam_id, game.id)));
    }
}

/// Your last screenshots and recordings of the game on this computer.
fn steam_media(ui: &mut Ui, game: &Shown, ctx: &mut Ctx) {
    use crate::builtin::screenshots::{Screenshots, steam::recordings};
    // Steam knows a game that was added to it by a number of its own.
    let id = game.custom.as_ref().and_then(|c| c.steam_app_id).map_or(game.id.into(), recordings::long_id);
    let of_page = ctx.state.game_pages.get(&game.id).and_then(|p| p.screenshots.clone());
    let read = ctx.with_ext("screenshots", |s: &mut Screenshots, ctx| {
        let tapes = s.tapes_of(ctx, id);
        // The page of a game that isn't from Steam brings none.
        let shots = if game.custom.is_some() { s.shots_of(id) } else { of_page };
        Some((tapes?, shots?))
    });
    let Some((tapes, shots)) = read.flatten() else { return };
    // The newest first, a picture or a recording.
    let mut all: Vec<(u64, Result<&client::ingame::LocalScreenshot, &recordings::Tape>)> = shots.iter().map(|s| (s.modified, Ok(s))).chain(tapes.iter().map(|t| (t.created(), Err(t)))).collect();
    all.sort_by_key(|m| std::cmp::Reverse(m.0));
    let manage = match all.len() {
        0 => {
            let clicked = boxed(ui, t!("Recordings and Screenshots"), Links { right: t!("Change My Screenshot Key"), ..Default::default() }, |ui| {
                words(ui, t!("You have no screenshots of this game yet"), LINK);
                ui.add_space(10.0);
                words(ui, &t!("To take one, press {keys} while you play.", keys = crate::overlay_keys::current().screenshot.label()), LINK);
                ui.add_space(16.0);
            });
            if clicked.is_some() {
                ctx.navigate("settings", Some("overlay".into()));
            }
            return;
        }
        1 => t!("Manage my recordings and screenshots").to_owned(),
        n => t!("Manage my {n} recordings and screenshots", n = n),
    };
    let mut open = None;
    let clicked = boxed(ui, t!("Recordings and Screenshots"), Links { right: &manage, ..Default::default() }, |ui| {
        let wide = (ui.available_width() / 2.0).floor();
        for (rect, (_, media)) in tiles(ui, all.len().min(4), vec2(wide, (wide * 9.0 / 16.0).round())).into_iter().zip(&all) {
            let name = media.map_or_else(|t| t.place(), |s| s.name.clone());
            let resp = spot(ui, ("shot", &name), rect, &name);
            match media {
                Ok(shot) if !w::paint_cover(ui, rect, &game_data::shot_uri(shot.thumb.as_ref().unwrap_or(&shot.path)), SQUARE) => _ = ui.painter().rect_filled(rect, SQUARE, hex(0x15181d)),
                Ok(_) => {}
                Err(tape) => _ = ctx.with_ext("screenshots", |s: &mut Screenshots, _| s.paint_tape(ui, rect, tape)),
            }
            s::focus(ui, &resp, rect, 0);
            if resp.clicked() {
                open = Some(format!("{id}/{name}"));
            }
        }
    });
    if let Some(place) = open.or_else(|| clicked.map(|_| id.to_string())) {
        ctx.navigate("screenshots", Some(place));
    }
}

/// Fewer than this percent of the players have a rare achievement. It glows.
const RARE: f32 = 10.0;

/// The picture of an achievement. `secret`: only that there is one.
pub(super) fn picture_of(ui: &Ui, rect: Rect, a: &model::Achievement, secret: bool) {
    // 0: Steam did not say how many.
    if a.unlocked && a.global_percent > 0.0 && a.global_percent < RARE {
        for (blur, alpha) in [(16, 0x66), (2, 0x99)] {
            let color = Color32::from_rgba_unmultiplied(0xff, 0xb8, 0x4e, alpha);
            ui.painter().add(egui::Shadow { offset: [0, 0], blur, spread: 1, color }.as_shape(rect, SQUARE));
        }
    }
    let url = if a.unlocked { &a.icon } else { &a.icon_gray };
    if secret {
        ui.painter().rect_filled(rect, SQUARE, hex(0x15181d));
        s::line(ui.painter(), rect.center(), Align::Center, "?", w::font_bold(22.0), white(0x80));
    } else if !w::paint_cover(ui, rect, url, SQUARE) {
        ui.painter().rect_filled(rect, SQUARE, hex(0x15181d));
        glyphs::paint(ui, rect.shrink(12.0), glyphs::TROPHY, white(if a.unlocked { 0xa0 } else { 0x40 }));
    }
}

/// The picture of an achievement, with its name in a tooltip.
fn medal(ui: &Ui, rect: Rect, a: &model::Achievement) {
    picture_of(ui, rect, a, false);
    let resp = ui.interact(rect, ui.scope_id().with(("medal", &a.name)), Sense::hover());
    resp.on_hover_ui(|ui| {
        ui.label(w::text_bold(&a.name, 13.0, Color32::WHITE));
        let about = if a.hidden && !a.unlocked { t!("Hidden until you unlock it") } else { a.description.as_str() };
        if !about.is_empty() {
            ui.label(w::text(about, 13.0, hex(0xe0e1e6)));
        }
    });
}

/// A row of achievements, and how many more there are.
fn medals(ui: &mut Ui, list: &[&model::Achievement], space: f32) {
    if list.is_empty() {
        return;
    }
    ui.add_space(space);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let fit = (((row.width() + 4.0) / 52.0) as usize).max(1);
    let place = |i: usize| Rect::from_min_size(row.min + vec2(52.0 * i as f32, 0.0), Vec2::splat(48.0));
    let shown = if list.len() > fit { fit - 1 } else { list.len() };
    for (i, a) in list[..shown].iter().enumerate() {
        medal(ui, place(i), a);
    }
    if shown < list.len() {
        let rect = place(shown);
        ui.painter().rect(rect, SQUARE, Color32::from_black_alpha(60), Stroke::new(1.0, white(0x30)), egui::StrokeKind::Inside);
        s::line(ui.painter(), rect.center(), Align::Center, &format!("+{}", list.len() - shown), w::font_bold(14.0), Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::game_page::{GameBadge, GameCard, Gameplay, Part};
    use crate::builtin::library::steam::game::tests::{Bench, button, key, painted, texts};

    #[test]
    fn a_note_keeps_its_field_while_it_is_written() {
        let mut bench = Bench::new(true);
        bench.frame(vec![]);
        let words = texts(&bench.frame(vec![]).1);
        let at = words.iter().find(|t| t.0 == "New Note").expect("the link").1 + vec2(5.0, 5.0);
        bench.frame(vec![egui::Event::PointerMoved(at)]);
        bench.frame(vec![button(at, true)]);
        bench.frame(vec![button(at, false)]);
        let write = |bench: &mut Bench, text: &str| bench.frame(vec![egui::Event::Text(text.into())]);
        bench.frame(vec![]);
        write(&mut bench, "a");
        assert_eq!(bench.library.notes.lock().unwrap().text(620), "a");
        bench.frame(vec![key(egui::Key::Backspace)]);
        assert_eq!(bench.library.notes.lock().unwrap().text(620), "");
        for letter in ["n", "e", "w"] {
            write(&mut bench, letter);
        }
        assert_eq!(bench.library.notes.lock().unwrap().text(620), "new", "written after it was empty");
        // Emptied and left: the box with the link is back.
        for _ in 0..3 {
            bench.frame(vec![key(egui::Key::Backspace)]);
        }
        bench.frame(vec![key(egui::Key::Escape)]);
        bench.frame(vec![]);
        assert!(texts(&bench.frame(vec![]).1).iter().any(|t| t.0 == "New Note"));
    }

    #[test]
    fn a_note_that_cannot_be_read_takes_no_text() {
        // A folder where the file should be.
        let dir = std::env::temp_dir().join(format!("aurora-page-notes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("620.txt")).unwrap();
        let mut bench = Bench::new(true);
        bench.library.notes = std::sync::Arc::new(std::sync::Mutex::new(crate::notes::Notes::in_folder(dir.clone())));
        bench.frame(vec![]);
        let words = texts(&bench.frame(vec![]).1);
        assert!(words.iter().any(|t| t.0.starts_with("Aurora can't read this note")));
        assert!(!words.iter().any(|t| t.0 == "New Note"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn friends_and_cards_have_their_boxes() {
        let mut bench = Bench::new(true);
        let friends: Vec<SteamId> = (100..130).collect();
        bench.apply(client::Event::Friends(friends.iter().map(|id| (*id, model::Relationship::Friend)).collect()));
        let who = |id: SteamId, game| model::Persona { steam_id: id, name: format!("Friend {id}"), game_app_id: game, ..Default::default() };
        bench.apply(client::Event::Personas(friends.iter().map(|id| who(*id, (*id == 100).then_some(620))).collect()));
        let time = |range: std::ops::Range<SteamId>, recent, total| range.map(|steam_id| PlayTime { steam_id, recent, total }).collect::<Vec<_>>();
        // 1 plays now, 7 lately, 20 before (two rows of 7 faces are shown), 1 wants it.
        let part = Part::Friends(Gameplay { in_game: time(100..101, 5, 900), played_recently: time(101..108, 270, 900), played_ever: time(108..128, 0, 60), in_wishlist: time(129..130, 0, 0), ..Default::default() });
        bench.apply(client::Event::GamePage { steam_id: 20, app_id: 620, part });
        let card = |owned| GameCard { title: format!("Card {owned}"), owned, ..Default::default() };
        let badge = GameBadge { level: 1, xp: 100, name: "Newcomer".into(), cards: vec![card(1), card(0)], ..Default::default() };
        bench.apply(client::Event::GamePage { steam_id: 20, app_id: 620, part: Part::Badge(Some(badge)) });
        bench.frame(vec![]);
        let words: Vec<String> = texts(&bench.frame(vec![]).1).into_iter().map(|t| t.0).collect();
        for text in [
            "1 friend in this game right now", "7 friends played it recently", "4.5 hrs played recently", "Show all recently played (2 more)",
            "20 friends played it before", "Show all previously played (6 more)", "1 friend wishlisted Portal 2",
            "TRADING CARDS", "Newcomer", "Level 1, XP: 100", "1 trading card still missing",
        ] {
            assert!(words.iter().any(|w| w == text), "no {text:?} in {words:?}");
        }
        assert_eq!(words.iter().filter(|w| *w == "4.5 hrs played recently").count(), 5);
        bench.library.steam.game.side.opened.insert((620, Group::Recent));
        let words: Vec<String> = texts(&bench.frame(vec![]).1).into_iter().map(|t| t.0).collect();
        assert_eq!(words.iter().filter(|w| *w == "4.5 hrs played recently").count(), 7);
        assert!(words.iter().any(|w| w == "Show Less"));
    }

    #[test]
    fn the_box_of_the_workshop_counts_what_the_account_has() {
        let mut bench = Bench::new(false);
        let mut words = |bench: &mut Bench| -> (Vec<String>, Vec<String>) {
            let sent = bench.frame(vec![]).0.into_iter().filter(|c| c.starts_with("LoadSubscriptions")).collect();
            (sent, texts(&bench.frame(vec![]).1).into_iter().map(|t| t.0).filter(|t| t.contains("Workshop subscription") || t.contains("My Subscriptions") || t == "Loading…").collect())
        };
        assert_eq!(words(&mut bench), (vec![], vec![]), "a game without a Workshop");
        bench.state.apps.as_mut().unwrap().get_mut(&620).unwrap().categories = vec![30];
        let (sent, there) = words(&mut bench);
        assert_eq!((sent.len(), there), (1, vec!["Loading…".to_owned(), "View My Subscriptions".into()]));
        // One of the three belongs to the game itself, and Steam's list leaves it out.
        let item = |id, by_game| client::workshop::Subscribed { entry: client::hub::FileEntry { id, ..Default::default() }, by_game, ..Default::default() };
        bench.apply(client::Event::Subscriptions { app_id: 620, result: Ok(vec![item(1, false), item(2, false), item(3, true)]) });
        assert_eq!(words(&mut bench), (vec![], vec!["You have 2 Workshop subscriptions.".into(), "View My Subscriptions".into()]));
        bench.apply(client::Event::WorkshopChanged { on: vec![], off: vec![1] });
        bench.apply(client::Event::WorkshopChangeDone { on: 0, off: 1, failed: 0, why: String::new() });
        let (sent, there) = words(&mut bench);
        assert_eq!((sent.len(), there[0].as_str()), (1, "You have 1 Workshop subscription."), "it asks again after a change");
    }

    /// Gives the extension of the screenshots what the client found on the disk.
    fn found(bench: &mut Bench, event: client::Event) {
        use crate::builtin::screenshots::Screenshots;
        bench.with(|_, cx| cx.with_ext("screenshots", |s: &mut Screenshots, cx| extensions::Extension::on_event(s, &event, cx)).unwrap());
    }

    #[test]
    fn the_box_of_the_screenshots_is_there_without_any() {
        let mut bench = Bench::new(true);
        bench.registry.register(crate::builtin::screenshots::Screenshots::default());
        let words = |bench: &mut Bench| texts(&bench.frame(vec![]).1);
        bench.apply(client::Event::GamePage { steam_id: 20, app_id: 620, part: Part::Screenshots(vec![]) });
        assert!(!words(&mut bench).iter().any(|t| t.0 == "You have no screenshots of this game yet"), "the recordings aren't read yet");
        found(&mut bench, client::Event::Recordings(client::recordings::Response::List { steam: vec![], own: vec![] }));
        bench.frame(vec![]);
        let all = words(&mut bench);
        for text in ["You have no screenshots of this game yet", "To take one, press F12 while you play."] {
            assert!(all.iter().any(|t| t.0 == text), "no {text:?} in {all:?}");
        }
        let at = all.iter().find(|t| t.0 == "Change My Screenshot Key").unwrap().1 + vec2(5.0, 5.0);
        let mut sent = Vec::new();
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(at, true)], vec![button(at, false)]] {
            sent.extend(bench.frame(events).0);
        }
        assert!(sent.contains(&"open settings".to_owned()), "{sent:?}");
    }

    #[test]
    fn a_game_that_was_added_to_steam_shows_its_recordings() {
        use crate::builtin::screenshots::steam::recordings::long_id;
        use local::recordings::{Recording, Session, Video};
        let mut bench = Bench::new(true);
        bench.registry.register(crate::builtin::screenshots::Screenshots::default());
        let long = long_id(0x8000_0007);
        let tape = |game| Recording { game, sessions: vec![Session { length: 5000, videos: vec![Video { to: 5000, ..Default::default() }], ..Default::default() }], ..Default::default() };
        found(&mut bench, client::Event::Recordings(client::recordings::Response::List { steam: vec![tape(long), tape(620)], own: vec![] }));
        let shot = |game| local::screenshots::Shot { game, name: "a.jpg".into(), path: "/a.jpg".into(), ..Default::default() };
        found(&mut bench, client::Event::Screenshots(client::screenshots::Response::Local(vec![shot(long), shot(620)])));
        let of = |steam_app_id| CustomGame { name: "My Game".into(), id: 7, steam_app_id, ..Default::default() };
        for (steam_app_id, text) in [(Some(0x8000_0007), "Manage my 2 recordings and screenshots"), (None, "You have no screenshots of this game yet")] {
            let game = Shown { id: 7, name: "My Game".into(), icon: None, installed: None, owned: None, custom: Some(of(steam_app_id)) };
            let egui = bench.egui.clone();
            let mut shapes = Vec::new();
            bench.with(|_, cx| {
                let mut out = egui.run_ui(egui::RawInput::default(), |ui| steam_media(ui, &game, cx));
                out.textures_delta.clear();
                shapes = out.shapes.into_iter().map(|s| s.shape).collect();
            });
            assert!(texts(&shapes).iter().any(|t| t.0 == text), "no {text:?} in {:?}", texts(&shapes));
        }
    }

    #[test]
    fn a_game_shows_the_soundtracks_that_belong_to_it() {
        let mut bench = Bench::new(true);
        let mut apps = bench.state.apps.clone().unwrap_or_default();
        let track = |number| model::Track { disc: 1, number, name: "Tune".into(), seconds: 100 };
        let album = model::Album { artist: "Mira".into(), tracks: vec![track(1), track(2)], ..Default::default() };
        for (app_id, parent) in [(7001, 620), (7002, 1)] {
            apps.insert(app_id, model::OwnedApp { app_id, name: format!("Soundtrack {app_id}"), kind: "music".into(), parent: Some(parent), album: Some(album.clone()), ..Default::default() });
        }
        bench.state.apps = Some(apps);
        bench.frame(vec![]);
        let words: Vec<String> = texts(&bench.frame(vec![]).1).into_iter().map(|t| t.0).collect();
        for text in ["ADDITIONAL CONTENT", "Soundtrack 7001", "Mira", "2 Tracks / 3:20"] {
            assert!(words.iter().any(|w| w == text), "no {text:?} in {words:?}");
        }
        assert!(words.iter().all(|w| w != "Soundtrack 7002"));
    }

    #[test]
    fn progress_comes_from_the_count_or_from_the_list() {
        let mut state = client::State::default();
        assert_eq!(progress_of(&state, 620), None);
        let a = |unlocked| model::Achievement { unlocked, ..Default::default() };
        state.achievement_list.insert(620, Ok(vec![a(true), a(false), a(false)]));
        assert_eq!(progress_of(&state, 620), Some((1, 3)));
        state.achievements.insert(620, (2, 3));
        assert_eq!(progress_of(&state, 620), Some((2, 3)));
        state.achievements.insert(570, (0, 0));
        assert_eq!(progress_of(&state, 570), None, "a game without achievements");
    }

    #[test]
    fn a_box_without_content_is_as_high_as_steams_and_long_links_are_stacked() {
        let mut heights = Vec::new();
        let shapes = painted(|ui| {
            ui.set_max_width(302.0);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            heights.clear();
            for left in ["", "A link that needs more than a half of the box"] {
                let top = ui.cursor().top();
                boxed(ui, "Notes", Links { left, right: "Another long link" }, |_| {});
                heights.push(ui.cursor().top() - top - 26.0 - 36.0);
            }
        });
        assert_eq!(heights, [55.0, 82.0]);
        // The title is #94a1a6.
        let title = shapes.iter().find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "NOTES" => Some(t.fallback_color),
            _ => None,
        });
        assert_eq!(title, Some(TITLE));
        let right = &texts(&shapes)[1];
        assert!(right.0 == "Another long link" && right.1.x > 150.0, "{right:?}");
    }
}
