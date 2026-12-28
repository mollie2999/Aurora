//! What stands around the offers on the page of a game: early access, the day
//! of its release, the press, the long texts that fold, and at the end other
//! games and the curators.

use super::*;
use crate::builtin::hub::rich::Doc;
use store::page::{Around, Left, Page, Question};

/// The band with other games: a row of them, and from one to the next.
const ROW: Vec2 = Vec2::new(1108.0, 299.0);
const TILE: Vec2 = Vec2::new(258.0, 159.0);
const TILE_STEP: f32 = 270.0;
/// How many of them stand in a row.
const SHOWN: usize = 4;

/// The long texts of one page, read once. Those of [`Page`] come later than the description.
pub(super) struct Texts {
    pub id: AppId,
    about: Doc,
    /// The rest was there.
    whole: bool,
    sections: Vec<(String, Doc)>,
    early: Vec<(Question, Doc)>,
    pub awards: Option<Doc>,
    legal: Option<Doc>,
}

/// In how long a game comes out, in the words of Steam's page.
fn time_left(seconds: u64) -> String {
    match Left::of(seconds) {
        Left::Months(n) => t!("{n} months|left", n = n),
        Left::Weeks(n) => t!("{n} weeks|left", n = n),
        Left::Days(n) => t!("{n} days|left", n = n),
        Left::Hours(n) => t!("{n} hours|left", n = n),
        Left::Minutes(1) => t!("1 minute|left").to_owned(),
        Left::Minutes(n) => t!("{n} minutes|left", n = n),
    }
}

/// "This game plans to unlock in approximately 2 weeks", "" when it is due by now.
pub(super) fn unlocks(until: u64, now: u64, addon: bool) -> String {
    if until <= now {
        return String::new();
    }
    let time = time_left(until - now);
    if addon { t!("This content plans to unlock in approximately {time}", time = time) } else { t!("This game plans to unlock in approximately {time}", time = time) }
}

/// The heading of the description, by Steam's number for the kind of article.
fn about(kind: u32) -> &'static str {
    match kind {
        4 => t!("About this content|store"),
        SOFTWARE => t!("About this software|store"),
        _ => t!("About this game|store"),
    }
}

fn question(q: Question) -> &'static str {
    match q {
        Question::Why => t!("Why Early Access?"),
        Question::HowLong => t!("Approximately how long will this game be in Early Access?"),
        Question::FullVersion => t!("How is the full version planned to differ from the Early Access version?"),
        Question::CurrentState => t!("What is the current state of the Early Access version?"),
        Question::Pricing => t!("Will the game be priced differently during and after Early Access?"),
        Question::Community => t!("How are you planning on involving the Community in your development process?"),
    }
}

/// Wrapped text whose first words have another color. Returns how high it is.
fn two_tone(ui: &Ui, at: Pos2, wide: f32, line: f32, parts: &[(&str, Color32)], font: egui::FontId) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wide;
    for (text, color) in parts {
        job.append(text, 0.0, egui::TextFormat { line_height: Some(line), ..egui::TextFormat::simple(font.clone(), *color) });
    }
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(at, galley.clone(), Color32::WHITE);
    galley
}

impl Store {
    /// Read the long texts of `id`, as far as they have arrived.
    pub(super) fn read_texts(&mut self, id: AppId, d: &Details, page: Option<&Page>) {
        if self.steam.game.now.texts.as_ref().is_none_or(|t| t.id != id) {
            self.steam.game.now.texts = Some(Texts { id, about: text::read(&d.about_html), whole: false, sections: Vec::new(), early: Vec::new(), awards: None, legal: None });
        }
        let texts = self.steam.game.now.texts.as_mut().unwrap();
        let Some(page) = page.filter(|_| !texts.whole) else { return };
        let some = |src: &str| (!src.is_empty()).then(|| text::read(src));
        texts.whole = true;
        texts.sections = page.sections.iter().map(|(title, src)| (title.clone(), text::read(src))).collect();
        texts.early = page.early.iter().flatten().map(|(q, src)| (*q, text::read(src))).collect();
        texts.awards = some(&page.awards);
        texts.legal = some(&page.legal);
    }

    /// Content that is cut when it is higher than `most`, until "Read more"
    /// under it is clicked. It fades into `ground`.
    pub(super) fn folded(&mut self, ui: &mut Ui, key: (AppId, &'static str), most: f32, ground: Color32, add: impl FnOnce(&mut Self, &mut Ui)) {
        let open = self.steam.game.unfolded.contains(&key);
        let top = ui.cursor().min;
        let wide = ui.available_width();
        let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(ui.available_rect_before_wrap()).layout(Layout::top_down(Align::Min)));
        inside.spacing_mut().item_spacing = Vec2::ZERO;
        let room = Rect::from_min_size(top, vec2(wide, most));
        if !open {
            inside.set_clip_rect(room.intersect(ui.clip_rect()));
        }
        add(self, &mut inside);
        let high = inside.min_rect().height();
        if open || high <= most {
            ui.allocate_rect(Rect::from_min_size(top, vec2(wide, high)), Sense::hover());
            return;
        }
        ui.allocate_rect(Rect::from_min_size(top, vec2(wide, most + 27.0)), Sense::hover());
        let p = ui.painter();
        w::gradient(p, room.with_min_y(room.bottom() - 53.0), ground.gamma_multiply(0.0), ground, false);
        p.hline(room.x_range(), room.bottom() + 0.5, Stroke::new(1.0, hex(0x2f4459)));
        let bar = Rect::from_min_size(pos2(top.x, room.bottom() + 1.0), vec2(wide, 26.0));
        let label = t!("Read more|fold");
        let resp = web::spot(ui, (key, "more"), bar, label);
        let k = web::over(ui, &resp);
        let lit = w::mix(hex(0x1f334c), hex(0x2c4a6e), k);
        let third = bar.width() / 3.0;
        w::gradient(p, bar.with_max_x(bar.left() + third), ground, lit, true);
        p.rect_filled(Rect::from_min_size(pos2(bar.left() + third, bar.top()), vec2(third, 26.0)), web::SQUARE, lit);
        w::gradient(p, bar.with_min_x(bar.right() - third), lit, ground, true);
        s::line(p, bar.center(), Align::Center, &label.to_uppercase(), w::font(12.0), w::mix(web::LINK, Color32::WHITE, k));
        if resp.clicked() {
            self.steam.game.unfolded.insert(key);
        }
    }

    /// What early access is, and what the makers of the game say about it.
    pub(super) fn early_access(&mut self, ui: &mut Ui, t: &Theme, id: AppId, d: &Details) {
        let answers = self.steam.game.now.texts.as_ref().map_or(0, |t| t.early.len());
        let (title, sub) = if d.coming_soon {
            (t!("Coming Soon To Early Access"), t!("The developers of this game intend to release as a work in progress, developing with the feedback of players."))
        } else {
            (t!("Early Access Game"), t!("Get instant access and start playing; get involved with this game as it develops."))
        };
        let ground = ui.painter().add(egui::Shape::Noop);
        let at = ui.cursor().min;
        let wide = ui.available_width();
        let room = wide - 22.0;
        let x = at.x + 11.0;
        s::line(ui.painter(), pos2(x, at.y + 33.0), Align::Min, title, w::font(30.0), Color32::WHITE);
        let sub = two_tone(ui, pos2(x, at.y + 53.0), room, 18.0, &[(sub, Color32::WHITE)], s::font_light(15.0));
        let y = at.y + 57.0 + sub.size().y;
        let note = [(t!("Note:|early"), hex(0xf9be3e)), (" ", Color32::WHITE), (t!("Games in Early Access are not complete and may or may not change further. If you are not excited to play this game in its current state, then you should wait to see if the game progresses further in development."), hex(0xb8e0fd))];
        let note = two_tone(ui, pos2(x, y), room, 15.0, &note, w::font(13.0));
        let last = note.rows.last().map_or(0.0, |r| r.rect().right());
        let more = t!("Learn more|early");
        // The link goes on behind the text, or to a line of its own.
        let fits = last + 8.0 + ui.painter().layout_no_wrap(more.to_owned(), w::font(13.0), Color32::WHITE).size().x <= room;
        let end = y + note.size().y + if fits { 0.0 } else { 15.0 };
        let link = web::link_at(ui, "early", pos2(if fits { x + last + 4.0 } else { x }, end - 7.5), more, w::font(13.0), hex(0xb8e0fd));
        ui.painter().hline(link.rect.x_range(), end - 0.5, Stroke::new(1.0, hex(0xb8e0fd)));
        if link.clicked() {
            crate::links::open_http("https://store.steampowered.com/earlyaccessfaq/");
        }
        let head = Rect::from_min_max(at + Vec2::splat(1.0), pos2(at.x + wide - 1.0, end + 9.0));
        ui.allocate_rect(Rect::from_min_max(at, pos2(at.x + wide, head.bottom())), Sense::hover());
        if answers > 0 {
            let (row, _) = ui.allocate_exact_size(vec2(wide, 41.0), Sense::hover());
            let says = s::capitals(ui.painter(), t!("What the developers have to say:"), w::font(11.0), 0.0, hex(0x61686d));
            s::galley(ui.painter(), pos2(x, row.top() + 20.0), Align::Min, says, hex(0x61686d));
            let open = self.steam.game.unfolded.contains(&(id, "early"));
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(x, ui.cursor().top()), vec2(room, f32::INFINITY))).layout(Layout::top_down(Align::Min)));
            inside.spacing_mut().item_spacing = Vec2::ZERO;
            let space = Rect::from_min_size(inside.cursor().min, vec2(room, 105.0));
            if !open {
                inside.set_clip_rect(space.intersect(ui.clip_rect()));
            }
            let look = text::Look { size: 14.0, line: 21.0, color: web::GREY, italic: true };
            let mut go = None;
            let texts = self.steam.game.now.texts.take();
            for (q, answer) in texts.iter().flat_map(|t| &t.early) {
                let (row, _) = inside.allocate_exact_size(vec2(room, 21.0), Sense::hover());
                let mut job = egui::text::LayoutJob::default();
                job.append(question(*q), 0.0, egui::TextFormat { italics: true, ..egui::TextFormat::simple(w::font(14.0), Color32::WHITE) });
                let words = s::cut_job(inside.painter(), job, room);
                s::galley(inside.painter(), row.left_center(), Align::Min, words, Color32::WHITE);
                go = text::show(&mut inside, t, &self.rt, &mut self.steam.game.films, answer, look).or(go);
                inside.add_space(10.0);
            }
            self.steam.game.now.texts = texts;
            let high = inside.min_rect().height();
            let folded = !open && high > 105.0;
            ui.allocate_exact_size(vec2(wide, if folded { 105.0 } else { high } + 9.0), Sense::hover());
            if folded {
                let label = t!("Read more|early").to_uppercase();
                let words = ui.painter().layout_no_wrap(label.clone(), w::font(11.0), web::LINK).size().x;
                let place = Rect::from_min_max(pos2(at.x + wide - words - 46.0, space.bottom() - 20.0), pos2(at.x + wide - 1.0, space.bottom() - 1.0));
                w::gradient(ui.painter(), place.with_max_x(place.left() + 20.0), web::GROUND.gamma_multiply(0.0), web::GROUND, true);
                ui.painter().rect_filled(place.with_min_x(place.left() + 20.0), web::SQUARE, web::GROUND);
                if web::link_at(ui, "early more", pos2(at.x + wide - 16.0 - words, place.center().y), &label, w::font(11.0), web::LINK).clicked() {
                    self.steam.game.unfolded.insert((id, "early"));
                }
            }
            if let Some(url) = go {
                crate::links::open_link(&url);
            }
        }
        let whole = Rect::from_min_max(at, pos2(at.x + wide, ui.cursor().top()));
        // The light comes from under the middle of the head.
        let light = pos2(head.left() + 0.6267 * head.width(), head.bottom());
        let far = vec2(0.6267 * head.width(), 0.6267 * head.height());
        let glow = s::shaded(head, 24, 6, 0.0, |p| w::mix(hex(0x57a4d0), hex(0x3f7293), ((p - light) / far).length().min(1.0)));
        let edge = egui::Shape::rect_stroke(whole, CornerRadius::same(4), Stroke::new(1.0, hex(0x4e81ae)), egui::StrokeKind::Inside);
        let back = egui::Shape::rect_filled(whole, CornerRadius::same(4), web::GROUND);
        ui.painter().set(ground, egui::Shape::Vec(vec![back, glow.into(), edge]));
        ui.add_space(20.0);
    }

    /// The day a game comes out, over what can be bought of it. One that can't
    /// be bought yet has the way to the wishlist under it.
    pub(super) fn release_box(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details, until: Option<u64>, sold: bool) {
        let now = unix_now();
        let left = until.map(|until| unlocks(until, now, d.kind == "dlc")).unwrap_or_default();
        let wide = ui.available_width();
        // The first line stands only over a game that can't be bought.
        let (first, title) = if sold { (0.0, t!("Coming {date}", date = d.release_date)) } else { (17.0, t!("Planned Release Date: {date}|store", date = d.release_date)) };
        let body = 40.0 + first + if left.is_empty() { 0.0 } else { 16.0 } + if sold { 15.0 } else { 17.0 };
        let wished = self.steam.wished.contains(&id);
        let ask = !sold && !wished && ctx.state.steam_id != 0;
        let (rect, _) = ui.allocate_exact_size(vec2(wide, body + if ask { 68.0 } else { 0.0 }), Sense::hover());
        w::gradient_rounded(ui.painter(), rect, hex(0x2a4860), hex(0x396583), true, CornerRadius::same(4));
        let ink = hex(0xd5d6d8);
        let x = rect.left() + 16.0;
        if !sold {
            s::line(ui.painter(), pos2(x, rect.top() + 21.0), Align::Min, t!("This game is not yet available on Steam"), w::font(13.0), ink.gamma_multiply(0.55));
        }
        let title = web::cut(ui.painter(), &title, w::font(24.0), ink, wide - 32.0);
        s::galley(ui.painter(), pos2(x, rect.top() + 26.0 + first), Align::Min, title, ink);
        s::line(ui.painter(), pos2(x, rect.top() + 49.0 + first), Align::Min, &left, s::font_light(13.0), ink);
        if ask {
            let foot = rect.with_min_y(rect.top() + body);
            ui.painter().rect_filled(foot, CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 }, Color32::from_black_alpha(100));
            two_tone(ui, foot.min + vec2(16.0, 17.0), 340.0, 15.0, &[(t!("Interested? Add to your wishlist and get notified when it becomes available."), hex(0x90a0ad))], w::font(13.0));
            let label = t!("Add to your wishlist");
            let words = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::WHITE).size().x;
            let button = Rect::from_min_size(pos2(foot.right() - 48.0 - words, foot.top() + 16.0), vec2(words + 32.0, 36.0));
            let resp = web::spot(ui, "remind", button, label);
            ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(hex(0x6e9d0b), hex(0x8bc53f), web::over(ui, &resp)));
            s::line(ui.painter(), button.center(), Align::Center, label, w::font(13.0), Color32::WHITE);
            if resp.clicked() {
                self.toggle_wishlist(ctx, id, false);
            }
        }
        ui.add_space(28.0);
    }

    /// Where players of a game in early access write about it.
    pub(super) fn early_talk(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 61.0), Sense::hover());
        w::gradient(ui.painter(), rect, hex(0x444b54), hex(0x5b626c), true);
        glyphs::paint(ui, Rect::from_center_size(rect.left_center() + vec2(31.0, 0.0), Vec2::splat(36.0)), glyphs::BUBBLES, hex(0x4a8fc7));
        let label = t!("See all discussions");
        let button = web::button_width(ui, label, Look::Tint) + 4.0;
        let frame = Rect::from_min_size(pos2(rect.right() - 15.0 - button, rect.top() + 13.0), vec2(button, 36.0));
        let room = frame.left() - rect.left() - 80.0;
        two_tone(ui, rect.min + vec2(55.0, 9.0), room.min(345.0), 22.0, &[(t!("Report bugs and leave feedback for this game on the discussion boards"), Color32::WHITE)], w::font(15.0));
        ui.painter().rect_filled(frame, CornerRadius::same(4), Color32::BLACK);
        if web::button_at(ui, "talk", frame.shrink(2.0), label, Look::Tint).clicked() {
            ctx.navigate("discussions", Some(id.to_string()));
        }
        ui.add_space(33.0);
    }

    /// What the press wrote.
    pub(super) fn press(&mut self, ui: &mut Ui, page: &Page) {
        if page.press.is_empty() {
            return;
        }
        web::section(ui, t!("Reviews|press"), None);
        for (i, press) in page.press.iter().enumerate() {
            if i > 0 {
                ui.add_space(18.0);
            }
            web::paragraph(ui, &format!("“{}”", press.quote.trim()), w::font(12.0), 18.0, SOFT, 0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            let score = if press.score.is_empty() { "– ".to_owned() } else { format!("{} – ", press.score) };
            let end = s::line(ui.painter(), row.left_center(), Align::Min, &score, w::font(12.0), SOFT).right();
            if press.url.is_empty() {
                s::line(ui.painter(), pos2(end, row.center().y), Align::Min, &press.site, w::font(12.0), Color32::WHITE);
            } else if web::link_at(ui, ("press", i), pos2(end, row.center().y), &press.site, w::font(12.0), Color32::WHITE).clicked() {
                crate::links::open_http(&press.url);
            }
        }
        ui.add_space(46.0);
    }

    /// The long texts of the page: editions, the description, what is in it for adults and what was made by a machine.
    pub(super) fn long_texts(&mut self, ui: &mut Ui, t: &Theme, id: AppId, page: &Page) {
        // Taken out for as long as they are drawn.
        let Some(texts) = self.steam.game.now.texts.take() else { return };
        let mut go = None;
        if !texts.sections.is_empty() {
            self.folded(ui, (id, "sections"), 300.0, web::GROUND, |store, ui| {
                for (i, (title, doc)) in texts.sections.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(33.0);
                    }
                    web::section(ui, title, None);
                    ui.add_space(-7.0);
                    go = text::show(ui, t, &store.rt, &mut store.steam.game.films, doc, text::Look::BODY).or(go.take());
                }
            });
            ui.add_space(33.0);
        }
        self.folded(ui, (id, "about"), 850.0, web::GROUND, |store, ui| {
            web::section(ui, about(page.kind), None);
            // Pictures and paragraphs bring the room over them along.
            ui.add_space(-7.0);
            go = text::show(ui, t, &store.rt, &mut store.steam.game.films, &texts.about, text::Look::BODY).or(go.take());
        });
        ui.add_space(33.0);
        let body = |ui: &mut Ui, text: &str, italic: bool| {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = ui.available_width();
            job.append(text, 0.0, egui::TextFormat { italics: italic, line_height: Some(21.0), ..egui::TextFormat::simple(w::font(14.0), SOFT) });
            ui.add(egui::Label::new(job));
        };
        for (title, intro, text) in [
            (t!("Mature Content Description"), t!("The developers describe the content like this:"), &page.mature),
            (t!("AI Generated Content Disclosure"), t!("The developers describe how their game uses AI Generated Content like this:"), &page.generated),
        ] {
            if !text.is_empty() {
                web::section(ui, title, None);
                body(ui, intro, false);
                ui.add_space(8.0);
                body(ui, text, true);
                ui.add_space(33.0);
            }
        }
        self.steam.game.now.texts = Some(texts);
        if let Some(url) = go {
            crate::links::open_link(&url);
        }
    }

    /// The small print of the makers.
    pub(super) fn legal(&mut self, ui: &mut Ui, t: &Theme, id: AppId) {
        let Some(texts) = self.steam.game.now.texts.take() else { return };
        if let Some(legal) = &texts.legal {
            self.folded(ui, (id, "legal"), 400.0, web::GROUND, |store, ui| {
                let look = text::Look { size: 11.0, line: 13.0, color: hex(0x566168), italic: false };
                if let Some(url) = text::show(ui, t, &store.rt, &mut store.steam.game.films, legal, look) {
                    crate::links::open_link(&url);
                }
            });
            ui.add_space(30.0);
        }
        self.steam.game.now.texts = Some(texts);
    }

    /// The light band under the page: other games of the makers, games like
    /// this one, and how many curators wrote about it. `full`: the whole width of the window.
    pub(super) fn others(&mut self, ui: &mut Ui, id: AppId, around: &Around, full: Rect) {
        let rows: Vec<(&store::page::Row, bool)> = around.makers.iter().map(|r| (r, true)).chain(around.similar.iter().map(|r| (r, false))).collect();
        if rows.is_empty() && around.curators == 0 {
            return;
        }
        if self.steam.game.now.others.as_ref().is_none_or(|o| o.0 != id) {
            let mut ids: Vec<AppId> = rows.iter().flat_map(|r| &r.0.apps).copied().collect();
            ids.sort_unstable();
            ids.dedup();
            let api = self.api.clone();
            self.steam.game.now.others = Some((id, self.fetch(async move { api.items(&ids).await.map(Arc::from) })));
        }
        let known = ready(&self.steam.game.now.others, id).unwrap_or_else(|| Arc::from([]));
        let ground = ui.painter().add(egui::Shape::Noop);
        let top = ui.cursor().top();
        ui.add_space(40.0);
        let wide = ui.available_width();
        for (i, (row, maker)) in rows.into_iter().enumerate() {
            let games: Vec<&QueryItem> = row.apps.iter().filter_map(|app| known.iter().find(|item| item.app_id == *app && item.app_id != id)).collect();
            // Those that are in the library go to the end.
            let safe: Vec<&QueryItem> = games.into_iter().filter(|g| self.safe(g.app_id) == Some(true)).collect();
            let (rest, owned): (Vec<_>, Vec<_>) = safe.into_iter().partition(|g| !self.owned.contains(&g.app_id));
            let games: Vec<&QueryItem> = rest.into_iter().chain(owned).collect();
            if games.is_empty() {
                continue;
            }
            let (space, _) = ui.allocate_exact_size(vec2(wide, ROW.y + 20.0), Sense::hover());
            let size = vec2(ROW.x.min(wide - 92.0), ROW.y);
            self.other_games(ui, i, Rect::from_min_size(pos2(space.center().x - size.x / 2.0, space.top()), size), row, maker, &games);
        }
        if around.curators > 0 {
            ui.add_space(30.0);
            let (space, _) = ui.allocate_exact_size(vec2(wide, 94.0), Sense::hover());
            let size = ROW.x.min(wide - 92.0);
            let place = Rect::from_min_size(pos2(space.center().x - size / 2.0, space.top()), vec2(size, 94.0));
            let page = format!("https://store.steampowered.com/curators/curatorsreviewing/?appid={id}");
            let mut open = curators(ui, place, around.curators);
            let all = t!("View all|curators");
            let words = ui.painter().layout_no_wrap(all.to_owned(), w::font(11.0), web::LINK).size().x;
            let button = Rect::from_min_size(pos2(place.right() - words - 11.0, place.top()), vec2(words + 8.0, 16.0));
            let resp = web::spot(ui, "curators", button, all);
            ui.painter().rect_filled(button, web::SQUARE, w::mix(hex(0x36566b), web::LINK, web::over(ui, &resp)));
            s::line(ui.painter(), button.center(), Align::Center, all, w::font(11.0), w::mix(web::LINK, Color32::WHITE, web::over(ui, &resp)));
            open |= resp.clicked();
            if open {
                crate::links::open_http(&page);
            }
        }
        ui.add_space(50.0);
        let band = Rect::from_min_max(pos2(full.left(), top), pos2(full.right(), ui.cursor().top()));
        let light = pos2(band.left() + 0.6 * band.width(), band.bottom());
        let mesh = s::shaded(band, 16, 8, 0.0, |p| w::mix(hex(0x394653), hex(0x273543), (vec2((p.x - light.x) / band.width(), (p.y - light.y) / band.height()).length() / 0.75).min(1.0)));
        ui.painter().set(ground, egui::Shape::mesh(mesh));
        ui.painter().hline(band.x_range(), band.bottom() + 0.5, Stroke::new(1.0, Color32::BLACK));
        ui.add_space(42.0);
    }

    /// A row of other games in a box: four of them, with arrows beside the box and the place in the list under it.
    fn other_games(&mut self, ui: &mut Ui, index: usize, rect: Rect, row: &store::page::Row, maker: bool, games: &[&QueryItem]) {
        let light = pos2(rect.left() + 0.6267 * rect.width(), rect.bottom());
        let far = 0.6267 * rect.size();
        ui.painter().add(egui::Shadow { offset: [0, 0], blur: 5, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(rect, CornerRadius::same(5)));
        ui.painter().add(s::shaded(rect, rect.width() as u32, 6, 5.0, |p| w::mix(hex(0x4d5864), hex(0x32414e), ((p - light) / far).length().min(1.0))));
        let color = if maker { Color32::WHITE } else { hex(0xacb2b8) };
        let label = t!("View all|store");
        let words = ui.painter().layout_no_wrap(label.to_owned(), w::font(13.0), Color32::WHITE).size().x;
        let button = Rect::from_min_size(pos2(rect.right() - 48.0 - words, rect.top() + 16.0), vec2(words + 32.0, 36.0));
        let title = s::capitals(ui.painter(), &row.title, if maker { s::font_light(16.0) } else { w::font(16.0) }, 1.0, color);
        let at = pos2(rect.left() + 16.0, rect.top() + 34.0);
        let clip = ui.painter().with_clip_rect(ui.clip_rect().intersect(Rect::from_min_max(rect.min, pos2(button.left() - 8.0, rect.bottom()))));
        s::galley(&clip, at, Align::Min, title, color);
        if !row.more.is_empty() {
            let resp = web::spot(ui, ("all", index), button, label);
            ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(s::BLUE, hex(0x47bfff), web::over(ui, &resp)));
            s::line(ui.painter(), button.center(), Align::Center, label, w::font(13.0), Color32::WHITE);
            if resp.clicked() {
                crate::links::open_http(&row.more);
            }
        }
        let shown = (((rect.width() - 32.0 + 12.0) / TILE_STEP) as usize).clamp(1, SHOWN);
        let last = games.len().saturating_sub(shown);
        if self.steam.game.now.places.len() <= index {
            self.steam.game.now.places.resize(index + 1, 0);
        }
        let first = self.steam.game.now.places[index].min(last);
        let offset = ui.ctx().animate_value_with_time(ui.scope_id().with(("others", index)), first as f32 * TILE_STEP, 0.25);
        let window = Rect::from_min_max(rect.min + vec2(16.0, 68.0), pos2(rect.right() - 12.0, rect.top() + 68.0 + TILE.y));
        let mut inside = ui.new_child(egui::UiBuilder::new().id_salt(("others", index)).max_rect(window));
        inside.set_clip_rect(window.intersect(ui.clip_rect()));
        let mut open = None;
        for (i, game) in games.iter().enumerate() {
            let place = Rect::from_min_size(window.min + vec2(TILE_STEP * i as f32 - offset, 0.0), TILE);
            if place.right() > window.left() && place.left() < window.right() && self.other_game(&mut inside, (index, i), place, game) {
                open = Some(game.app_id);
            }
        }
        // Its place in the list: a line with a thicker part.
        if last > 0 {
            let line = Rect::from_min_max(pos2(rect.left() + 26.0, rect.top() + 264.0), pos2(rect.right() - 26.0, rect.top() + 267.0));
            ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, hex(0x616b75)));
            let wide = line.width() * shown as f32 / games.len() as f32;
            let x = line.left() + (line.width() - wide) * offset / (last as f32 * TILE_STEP);
            ui.painter().rect_filled(Rect::from_min_size(pos2(x, line.top()), vec2(wide, 3.0)), web::SQUARE, hex(0x8b939b));
            let y = rect.top() + 152.0;
            if web::arrow(ui, ("others", index), pos2(rect.left() - 27.0, y), false) {
                self.steam.game.now.places[index] = if first == 0 { last } else { first.saturating_sub(shown) };
            }
            if web::arrow(ui, ("others", index), pos2(rect.right() + 27.0, y), true) {
                self.steam.game.now.places[index] = if first == last { 0 } else { (first + shown).min(last) };
            }
        }
        if let Some(app) = open {
            self.open(View::App(app));
        }
    }

    /// A game in such a row: its picture and under it a black bar with the price. True when clicked.
    fn other_game(&mut self, ui: &mut Ui, key: (usize, usize), rect: Rect, game: &QueryItem) -> bool {
        let resp = web::spot(ui, ("other", key), rect, &game.name);
        let picture = rect.with_max_y(rect.top() + 121.0);
        web::pictured(ui, &resp, picture, &game.name, &[&game.header], self.steam_mark(game.app_id));
        self.micro(ui, game.app_id, picture, web::SQUARE, resp.hovered());
        let bar = rect.with_min_y(picture.bottom());
        let p = ui.painter();
        p.rect_filled(bar, CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, Color32::BLACK);
        let label = web::price_text(&game.price);
        let y = bar.center().y;
        let Some(old) = web::before(&game.price) else {
            let left = s::line(p, pos2(bar.right() - 8.0, y), Align::Max, &label, w::font(15.0), Color32::WHITE).left();
            if game.price.lowest.is_some() {
                web::sale_tag(p, Rect::from_min_size(pos2(left - 44.0, bar.top()), vec2(36.0, bar.height())), 24.0, web::OFFER, web::OFFER_TEXT);
            }
            return resp.clicked();
        };
        let new = s::line(p, pos2(bar.right() - 8.0, y + 7.0), Align::Max, &label, w::font(15.0), Color32::WHITE).left();
        let left = web::old_price(p, pos2(bar.right() - 8.0, y - 9.0), &old, 11.0, hex(0x8b929a)).min(new);
        let cut = p.layout_no_wrap(format!("-{}%", game.price.discount), w::font_medium(21.0), web::OFFER_TEXT);
        let block = Rect::from_min_max(pos2(left - 8.0 - cut.size().x - 16.0, bar.top()), pos2(left - 8.0, bar.bottom()));
        p.rect_filled(block, web::SQUARE, web::OFFER);
        s::galley(p, block.center(), Align::Center, cut, web::OFFER_TEXT);
        resp.clicked()
    }
}

/// How many curators wrote about the game. True when the link in it was clicked.
fn curators(ui: &mut Ui, rect: Rect, count: u64) -> bool {
    let p = ui.painter();
    s::line(p, rect.min + vec2(0.0, 15.0), Align::Min, t!("What Curators Say"), w::font(14.0), Color32::WHITE);
    let rule = Rect::from_min_size(rect.min + vec2(0.0, 27.0), vec2(rect.width() * 0.6, 1.0));
    w::gradient(p, rule, hex(0x3a6e8b), hex(0x3a6e8b).gamma_multiply(0.0), true);
    let field = rect.with_min_y(rect.top() + 38.0);
    p.rect_filled(field, web::SQUARE, Color32::from_black_alpha(48));
    let text = t!("{n} Curators have reviewed this product. Click <here> to see them.", n = web::count(count));
    // The word between the marks is the link.
    let (before, rest) = text.split_once('<').unwrap_or((&text, ""));
    let (link, after) = rest.split_once('>').unwrap_or((rest, ""));
    let font = || w::font(14.0);
    let end = s::line(p, field.left_center() + vec2(20.0, 0.0), Align::Min, before, font(), SOFT).right();
    let resp = web::link_at(ui, "curators here", pos2(end, field.center().y), link, font(), Color32::WHITE);
    s::line(ui.painter(), pos2(resp.rect.right(), field.center().y), Align::Min, after, font(), SOFT);
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::page::{Press, Row};

    fn has(texts: &[(Rect, String)], text: &str) -> bool {
        texts.iter().any(|t| t.1 == text)
    }

    fn at(texts: &[(Rect, String)], text: &str) -> Rect {
        texts.iter().find(|t| t.1 == text).unwrap_or_else(|| panic!("no {text:?} in {texts:?}")).0
    }

    fn done<T: ?Sized>(v: Arc<T>) -> Shared<Arc<T>> {
        Arc::new(Mutex::new(Load::Ready(v)))
    }

    #[test]
    fn a_game_says_when_it_unlocks() {
        assert_eq!(unlocks(1_000_000 + 1_625_817, 1_000_000, false), "This game plans to unlock in approximately 2 weeks");
        assert_eq!(unlocks(1_000_000 + 7_050_983, 1_000_000, true), "This content plans to unlock in approximately 2 months");
        assert_eq!((unlocks(90, 30, false).as_str(), unlocks(30, 30, false).as_str()), ("This game plans to unlock in approximately 1 minute", ""));

        let game = Details { name: "Game".into(), release_date: "14 Jan, 2027".into(), coming_soon: true, ..Default::default() };
        let until = unix_now() + 15 * 86_400;
        let mut bench = Bench::new();
        // The box of a game that is sold already is 71 high, as on Steam's page.
        let (_, texts) = bench.frame(|store, ui, _, ctx| store.release_box(ui, ctx, 1, &game, Some(until), true));
        assert!(has(&texts, "Coming 14 Jan, 2027") && has(&texts, "This game plans to unlock in approximately 2 weeks") && !has(&texts, "Add to your wishlist"), "{texts:?}");
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, ctx: &mut Ctx| store.release_box(ui, ctx, 1, &game, Some(until), false);
        let texts = bench.frame(draw).1;
        assert!(has(&texts, "This game is not yet available on Steam"), "{texts:?}");
        bench.click(at(&texts, "Add to your wishlist").center(), draw);
        assert!(matches!(bench.sent[..], [Command::WishlistAdd { app_id: 1 }]), "{:?}", bench.sent);
        // It is on the wishlist now: nothing to ask.
        bench.store.steam.wished.insert(1);
        assert!(!has(&bench.frame(draw).1, "Add to your wishlist"));
    }

    #[test]
    fn a_long_text_is_cut_until_it_is_opened() {
        let mut bench = Bench::new();
        let mut high = 0.0;
        let mut draw = |bench: &mut Bench, lines: usize, click: Option<Pos2>| {
            let add = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let top = ui.cursor().top();
                store.folded(ui, (1, "about"), 100.0, web::GROUND, |_, ui| {
                    for i in 0..lines {
                        ui.allocate_exact_size(vec2(200.0, 30.0), Sense::hover());
                        s::line(ui.painter(), pos2(0.0, 30.0 * i as f32 + 15.0), Align::Min, "line", w::font(12.0), Color32::WHITE);
                    }
                });
                high = ui.cursor().top() - top;
            };
            let texts = match click {
                Some(at) => bench.click(at, add),
                None => bench.frame(add),
            };
            (high, texts.1)
        };
        // Three lines fit. Ten do not: 100 of them and the bar under it.
        let (high, texts) = draw(&mut bench, 3, None);
        assert!(high == 90.0 && !has(&texts, "READ MORE"), "{high} {texts:?}");
        let (high, texts) = draw(&mut bench, 10, None);
        assert_eq!(high, 127.0);
        let (high, texts) = draw(&mut bench, 10, Some(at(&texts, "READ MORE").center()));
        assert!(high == 300.0 && !has(&texts, "READ MORE"), "{high}");
    }

    #[test]
    fn early_access_brings_the_answers_of_its_makers() {
        let answer = |n: usize| format!("Answer {n}. {}", "A long story about it. ".repeat(20));
        let page = Page { early: Some(vec![(Question::Why, answer(1)), (Question::HowLong, answer(2))]), ..Default::default() };
        let mut game = Details { name: "Game".into(), ..Default::default() };
        let mut bench = Bench::new();
        let draw = |bench: &mut Bench, game: &Details, click: Option<Pos2>| {
            let mut high = 0.0;
            let add = |store: &mut Store, ui: &mut Ui, t: &Theme, _: &mut Ctx| {
                let mut left = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(LEFT, 1000.0))).layout(Layout::top_down(Align::Min)));
                left.spacing_mut().item_spacing = Vec2::ZERO;
                store.read_texts(1, game, Some(&page));
                store.early_access(&mut left, t, 1, game);
                high = left.min_rect().height();
            };
            let texts = match click {
                Some(at) => bench.click(at, add),
                None => bench.frame(add),
            };
            (texts.1, high)
        };
        let (texts, folded) = draw(&mut bench, &game, None);
        assert!(has(&texts, "Early Access Game") && has(&texts, "Why Early Access?"), "{texts:?}");
        let (_, open) = draw(&mut bench, &game, Some(at(&texts, "READ MORE").center()));
        assert!(open > folded + 50.0, "{folded} {open}");
        game.coming_soon = true;
        assert!(has(&draw(&mut bench, &game, None).0, "Coming Soon To Early Access"));
    }

    #[test]
    fn the_press_is_quoted_with_its_note() {
        let press = |quote: &str, score: &str| Press { quote: quote.into(), score: score.into(), site: "IGN".into(), url: "https://ign.com/".into() };
        let page = Page { press: vec![press("Good. ", "10/10"), press("Fine", "")], ..Default::default() };
        let texts = Bench::new().frame(|store, ui, _, _| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            store.press(ui, &page);
        }).1;
        assert!(has(&texts, "“Good.”") && has(&texts, "10/10 – ") && has(&texts, "– ") && has(&texts, "IGN"), "{texts:?}");
        // From one quote to the next: three lines of 18.
        assert!((at(&texts, "“Fine”").top() - at(&texts, "“Good.”").top() - 54.0).abs() <= 1.0);
        assert!(Bench::new().frame(|store, ui, _, _| store.press(ui, &Page::default())).1.is_empty());
    }

    #[test]
    fn other_games_stand_in_rows_of_four_that_can_be_turned() {
        let game = |id: AppId| QueryItem { app_id: id, name: format!("Game {id}"), header: format!("https://a.example/{id}.jpg"), price: store::Price { final_: Some(id.into()), formatted: Some(format!("{id}€")), ..Default::default() }, ..Default::default() };
        let around = Around { similar: Some(Row { title: "More like this".into(), more: "https://store.steampowered.com/recommended/morelike/app/1/".into(), apps: (2..=10).collect() }), curators: 1852, ..Default::default() };
        let mut bench = Bench::new();
        bench.store.steam.game.now.others = Some((1, done(Arc::from((1..=10).map(game).collect::<Vec<_>>()))));
        for id in 1..=10 {
            bench.store.ratings.lock().unwrap().insert(id, Vec::new());
        }
        // The first one is in the library: it goes to the end.
        bench.store.owned.insert(2);
        let draw = |store: &mut Store, ui: &mut Ui, _: &Theme, _: &mut Ctx| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let full = ui.max_rect();
            w::centered(ui, WIDE, 26.0, |ui| store.others(ui, 1, &around, full));
        };
        let texts = bench.frame(draw).1;
        // The box is 1108 wide, 40 under the start of the band; its tiles are 270 apart and their prices end 8 before them.
        assert!(has(&texts, "MORE LIKE THIS") && has(&texts, "View all") && has(&texts, "here"), "{texts:?}");
        let right = |text: &str| at(&texts, text).right().round();
        for (text, x) in [("3€", 338.0), ("4€", 608.0), ("5€", 878.0), ("6€", 1148.0)] {
            assert!((right(text) - x).abs() <= 1.0, "{text}: {}", right(text));
        }
        assert!(!has(&texts, "2€") && texts.iter().any(|t| t.1.contains("1,852 Curators")), "{texts:?}");
        // The arrow at the right turns to the next four; the time lets the row arrive.
        bench.click(pos2(1180.0 + 27.0, 40.0 + 152.0), draw);
        let texts = bench.frame(draw).1;
        assert!(has(&texts, "7€") && has(&texts, "10€") && !has(&texts, "6€"), "{texts:?}");
        bench.click(at(&texts, "7€").center(), draw);
        assert!(bench.store.view == View::App(7));
    }
}
