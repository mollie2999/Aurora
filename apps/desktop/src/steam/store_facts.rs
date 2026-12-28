//! The boxes at the right of the page of a game, from its features to its
//! awards, in the order of Steam's page.

use super::*;
use store::page::{Around, Page};
use store::search::Search;

/// Features for controllers and for accessibility stand apart from the others,
/// the latter in Steam's four groups.
const PADS: [u32; 8] = [18, 28, 55, 56, 57, 58, 59, 60];
const ACCESS: [(&str, &[u32]); 4] = [
    ("Gameplay|accessibility", &[78, 79]),
    ("Visual|accessibility", &[64, 65, 13, 66, 67, 81, 82]),
    ("Audio|accessibility", &[68, 69, 70, 71]),
    ("Input|accessibility", &[74, 75, 76, 77, 80, 72, 73]),
];

/// What Valve's test of a game for the Steam Deck can say, by the end of Steam's names for it.
const DECK_TESTS: [(&str, &str); 39] = [
    ("AudioOutputHasNonblockingIssues", "Small problems with the sound on Steam Deck"),
    ("AuxFunctionalityNotAccessible_MapEditor", "The map editor can't be used on Steam Deck"),
    ("CloudSavesNotEnabledByDefault", "Saves go to Steam Cloud only after you turn that on in the game's settings"),
    ("ControllerGlyphsDoNotMatchDeckDevice", "The game sometimes shows keys, a mouse or the buttons of another controller"),
    ("ControllerGlyphsMatchDeckDevice", "The game shows the buttons of the Steam Deck"),
    ("CrossPlatformCloudSavesNotSupported", "Saves can't be carried over to another system"),
    ("DefaultConfigurationIsNotPerformant", "To run smoothly on Steam Deck, the game needs other graphics settings than its own"),
    ("DefaultConfigurationIsPerformant", "The game runs smoothly on Steam Deck with the graphics settings it starts with"),
    ("DefaultControllerConfigFullyFunctional", "Everything in the game can be reached with its own controller layout"),
    ("DefaultControllerConfigNotFullyFunctional", "Some things can't be reached with the game's own controller layout: they need the touchscreen, the on-screen keyboard or a layout from the community"),
    ("DeviceCompatibilityWarningsShown", "A warning about compatibility appears on Steam Deck, but the game runs well"),
    ("DisplayOutputHasNonblockingIssues", "Small problems with the picture on Steam Deck"),
    ("DisplayOutputNotCorrectlyScaled", "The picture has the wrong size on Steam Deck; you may have to set the resolution yourself"),
    ("ExternalControllersNotSupportedLocalMultiplayer", "Controllers connected by Bluetooth or USB don't work for several players on one Deck"),
    ("ExternalControllersNotSupportedPrimaryPlayer", "The game doesn't pick a controller connected by Bluetooth or USB on its own; you may have to choose it in the Quick Access menu"),
    ("FirstTimeSetupRequiresActiveInternetConnection", "The first start needs an Internet connection"),
    ("GameOrLauncherDoesntExitCleanly", "The game doesn't always close by itself; you may have to end it from the Steam overlay"),
    ("GamepadNotEnabledByDefault", "Controllers work only after you turn them on in the game's settings"),
    ("HDRMustBeManuallyEnabled", "HDR is available once you turn it on in the game's settings"),
    ("InterfaceTextIsLegible", "The text in the game is easy to read on Steam Deck"),
    ("InterfaceTextIsNotLegible", "Part of the text in the game is small and hard to read"),
    ("LauncherInteractionIssues", "The launcher or the setup of the game may need the touchscreen or the on-screen keyboard, or have text that is hard to read"),
    ("MultiWindowAppAutomaticallySetsFocus", "The game opens several windows; you may have to bring the right one to the front from the Steam overlay"),
    ("NativeResolutionNotDefault", "The game can use the full resolution of the Deck's screen, but you may have to set it yourself"),
    ("NativeResolutionNotSupported", "The game can't use the resolution of the Deck's screen and may run less smoothly"),
    ("NotFullyFunctionalWithoutExternalKeyboard", "Some parts of the game are easier with a keyboard connected"),
    ("ResumeFromSleepNotFunctional", "After the Deck wakes from sleep, the game may have problems for a while"),
    ("SimultaneousInputGyroTrackpadFriendly", "You can move with the sticks and aim with the gyroscope or a trackpad as with a mouse at the same time"),
    ("SingleplayerGameplayRequiresActiveInternetConnection", "Playing alone needs an Internet connection too"),
    ("SteamOSDoesNotSupport", "Valve hasn't got this game to work on Steam Deck yet"),
    ("SteamOSDoesNotSupport_OperatingSystem", "The game needs an operating system that Steam Deck can't run yet"),
    ("SteamOSDoesNotSupport_Retired", "The game has been withdrawn or can't be played any more, so it isn't supported on Steam Deck"),
    ("SteamOSDoesNotSupport_Software", "This is software and not a game; it isn't supported on Steam Deck"),
    ("SteamOSDoesNotSupport_VR", "VR games don't run on Steam Deck"),
    ("TextInputDoesNotAutomaticallyInvokesKeyboard", "To type in some places, you have to open the on-screen keyboard yourself"),
    ("UnsupportedAntiCheatConfiguration", "The anti-cheat of this game isn't set up for Steam Deck"),
    ("UnsupportedAntiCheat_Other", "The game uses an anti-cheat or an online service that doesn't work on Steam Deck"),
    ("UnsupportedGraphicsPerformance", "No graphics settings make this game run well on Steam Deck"),
    ("VideoPlaybackHasNonblockingIssues", "Some films in the game may be missing or not play properly"),
];

/// A row of a list of features: the bar with the name, and a glyph on dark ground before it.
fn feature_row(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, name: &str, glyph: Option<glyphs::Glyph>) -> Response {
    let words = web::cut(ui.painter(), name, w::font(12.0), Color32::PLACEHOLDER, ui.available_width() - 54.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let row = row.with_max_y(row.bottom() - 2.0);
    let resp = web::spot(ui, id, row, name);
    let k = web::over(ui, &resp);
    let p = ui.painter();
    let bar = row.with_min_x(row.left() + 38.0);
    p.rect_filled(row.with_max_x(bar.left()), web::SQUARE, hex(0x0b1016));
    p.rect_filled(bar, web::SQUARE, w::mix(hex(0x14222c), web::LINK, 0.3 * k));
    if let Some(glyph) = glyph {
        glyphs::paint(ui, Rect::from_center_size(pos2(row.left() + 19.0, row.center().y), Vec2::splat(16.0)), glyph, hex(0xdce0e4));
    }
    let color = w::mix(web::LINK, Color32::WHITE, k);
    s::galley(p, bar.left_center() + vec2(8.0, 0.0), Align::Min, words, color);
    resp
}

/// `text` in lines of at most `width`, `line` high.
fn wrapped(ui: &Ui, text: &str, font: egui::FontId, line: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let format = egui::TextFormat { line_height: Some(line), ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), format);
    job.wrap.max_width = width;
    ui.painter().layout_job(job)
}

/// A line of a [`warning`].
enum Line<'a> {
    Head(String),
    Text(String),
    Link(&'a str, &'a str),
}

/// What to know before buying: gold on a veil of gold, or blue when it is
/// `calm`. Returns the address that was clicked.
fn warning(ui: &mut Ui, calm: bool, lines: &[Line]) -> Option<String> {
    ui.add_space(12.0);
    let wide = ui.available_width() - 16.0;
    let laid: Vec<_> = lines
        .iter()
        .map(|line| match line {
            Line::Head(text) => wrapped(ui, text, w::font(12.0), 17.0, if calm { web::LINK } else { hex(0xe1c48a) }, wide),
            Line::Text(text) => wrapped(ui, text, w::font(12.0), 17.0, Color32::WHITE, wide),
            Line::Link(text, _) => wrapped(ui, text, w::font(12.0), 17.0, Color32::WHITE, wide),
        })
        .collect();
    // A text stands 4 under the head, links follow it closely.
    let gap = |line: &Line| if matches!(line, Line::Text(_)) { 4.0 } else { 0.0 };
    let high = laid.iter().zip(lines).map(|(g, l)| g.size().y + gap(l)).sum::<f32>() + 8.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), Sense::hover());
    let shade = |p: Pos2| w::mix(hex(0x474131), hex(0x75684c), ((p.x - rect.left()) / rect.width() + (p.y - rect.top()) / rect.height()) / 2.0);
    if calm {
        ui.painter().rect_filled(rect, web::SQUARE, hex(0x14222c));
    } else {
        ui.painter().add(s::shaded(rect, 8, 2, 0.0, shade));
    }
    let mut clicked = None;
    let mut at = rect.min + vec2(8.0, 4.0);
    for (galley, line) in laid.into_iter().zip(lines) {
        at.y += gap(line);
        let size = galley.size();
        ui.painter().galley(at, galley, Color32::WHITE);
        if let Line::Link(text, url) = line
            && web::spot(ui, ("warning", *text), Rect::from_min_size(at, size), text).clicked()
        {
            clicked = Some((*url).to_owned());
        }
        at.y += size.y;
    }
    clicked
}

/// A small square with an arrow out of it: the link leaves the store.
fn leaves(p: &egui::Painter, at: Pos2, color: Color32) {
    let line = Stroke::new(1.0, color);
    p.add(egui::Shape::line(vec![at + vec2(3.5, -1.5), at + vec2(0.5, -1.5), at + vec2(0.5, 4.5), at + vec2(6.5, 4.5), at + vec2(6.5, 1.5)], line));
    p.line_segment([at + vec2(3.0, 2.0), at + vec2(7.5, -2.5)], line);
    p.add(egui::Shape::line(vec![at + vec2(4.8, -2.8), at + vec2(7.8, -2.8), at + vec2(7.8, 0.2)], line));
}

/// The name of a site by Steam's number for it, and a glyph of ours.
fn site(kind: u32) -> Option<(&'static str, glyphs::Glyph)> {
    Some(match kind {
        1 => ("YouTube", glyphs::WATCH),
        2 => ("Facebook", glyphs::PEOPLE),
        3 => ("X", glyphs::CLOSE),
        4 => ("Twitch", glyphs::BUBBLE),
        5 => ("Discord", glyphs::BUBBLE),
        7 => ("VK", glyphs::PEOPLE),
        8 => ("bilibili", glyphs::WATCH),
        9 => ("Weibo", glyphs::BUBBLE),
        11 => ("Instagram", glyphs::LENS),
        14 => ("TikTok", glyphs::NOTE),
        15 => ("Telegram", glyphs::BUBBLE),
        19 => ("Douyin", glyphs::NOTE),
        _ => return None,
    })
}

/// A tile for all of something: grey on dark, its words in the middle.
pub(super) fn all_tile(ui: &Ui, id: &str, rect: Rect, label: &str) -> bool {
    let resp = web::spot(ui, id, rect, label);
    let color = w::mix(hex(0x9a9fa5), Color32::WHITE, web::over(ui, &resp));
    ui.painter().rect_filled(rect, web::SQUARE, hex(0x1d1f23));
    let format = egui::TextFormat { line_height: Some(16.0), ..egui::TextFormat::simple(w::font(13.0), color) };
    let mut job = egui::text::LayoutJob::single_section(label.to_owned(), format);
    job.wrap.max_width = rect.width() - 6.0;
    job.halign = Align::Center;
    let text = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.center().x, rect.center().y - text.size().y / 2.0), text, color);
    resp.clicked()
}

impl Store {
    /// What the game offers, how it can be played and what to know before buying it.
    pub(super) fn features(&mut self, ui: &mut Ui, id: AppId, d: &Details, page: &Page, around: &Around) {
        let has = |feature: u32| d.categories.iter().any(|c| c.0 == feature);
        let access: Vec<(&str, Vec<&(u32, String)>)> = ACCESS
            .iter()
            .map(|(name, ids)| (*name, ids.iter().filter_map(|id| d.categories.iter().find(|c| c.0 == *id)).collect::<Vec<_>>()))
            .filter(|group| !group.1.is_empty())
            .collect();
        let count: usize = access.iter().map(|g| g.1.len()).sum();
        let special = |id: u32| PADS.contains(&id) || access.iter().any(|g| g.1.iter().any(|c| c.0 == id));
        // The old word for VR says nothing beside the newer two, and Steam's page leaves it out.
        let plain: Vec<&(u32, String)> = d.categories.iter().filter(|c| !special(c.0) && !(c.0 == 31 && (has(53) || has(54)))).collect();
        if d.categories.is_empty() && page.account.is_none() && page.drm.is_none() && page.agreements.is_empty() && page.anticheat.is_none() {
            return;
        }
        let mut go: Option<(&'static str, u32)> = None;
        let mut web_page = None;
        let mut open = self.steam.game.access == Some(id);
        dark(ui, 16.0, |ui| {
            for (feature, name) in plain {
                if feature_row(ui, feature, name, Some(super::feature(*feature))).clicked() {
                    go = Some(filter_of(*feature));
                }
            }
            if count > 0 {
                let resp = feature_row(ui, "access", &t!("Accessibility Features ({n})|store", n = count), Some(glyphs::ACCESS));
                let help = pos2(resp.rect.right() - 18.0, resp.rect.center().y);
                ui.painter().circle_filled(help, 9.5, hex(0x28343d));
                s::line(ui.painter(), help, Align::Center, "?", w::font(12.0), Color32::WHITE);
                if resp.on_hover_text(t!("What the makers of the game say it has. A click shows the list.")).clicked() {
                    open = !open;
                }
                if open {
                    for (name, list) in &access {
                        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                        s::line(ui.painter(), head.left_center() + vec2(38.0, 1.0), Align::Min, &i18n::tr_dyn(name), w::font(12.0), web::GREY);
                        for (feature, name) in list {
                            if feature_row(ui, feature, name, None).clicked() {
                                go = Some(("accessibility", *feature));
                            }
                        }
                    }
                }
            }
            if PADS.into_iter().any(has) {
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                let title = if has(28) { t!("Full controller support|store") } else { t!("Partial controller support|store") };
                s::line(ui.painter(), head.left_center() + vec2(0.0, 2.0), Align::Min, title, w::font(12.0), web::GREY);
                let only_usb = |name: &str, wireless: bool| if wireless { name.to_owned() } else { t!("{name} (USB only)", name = name) };
                let (ps4, ps5) = (has(55) || has(56), has(57) || has(58));
                let mut pads = vec![(if has(28) { 28 } else { 18 }, t!("Xbox Controllers|store").to_owned())];
                if ps4 && ps5 && has(56) == has(58) {
                    pads.push((57, only_usb(t!("PlayStation Controllers|store"), has(56))));
                } else {
                    pads.extend(ps4.then(|| (55, only_usb(t!("DualShock Controllers|store"), has(56)))));
                    pads.extend(ps5.then(|| (57, only_usb(t!("DualSense Controllers|store"), has(58)))));
                }
                if has(59) {
                    pads.push((59, t!("Steam Input API").to_owned()));
                }
                if has(60) {
                    pads.push((60, t!("Gamepad Preferred|store").to_owned()));
                }
                for (feature, name) in pads {
                    if feature_row(ui, ("pad", feature), &name, Some(glyphs::PAD)).clicked() {
                        go = Some(("controllersupport", feature));
                    }
                }
            }
            if let Some(name) = &page.drm {
                warning(ui, false, &[Line::Head(t!("Incorporates 3rd-party DRM: {name}", name = name))]);
            }
            if let Some((name, linked)) = &page.account {
                let text = t!("Requires 3rd-Party Account: {name}", name = name);
                let text = if *linked { format!("{text} ({})", t!("Supports Linking to Steam Account")) } else { text };
                warning(ui, false, &[Line::Head(text)]);
            }
            if !page.agreements.is_empty() {
                let head = Line::Head(t!("Requires agreement to a 3rd-party EULA").to_owned());
                let lines: Vec<_> = std::iter::once(head).chain(page.agreements.iter().map(|(name, url)| Line::Link(name, url))).collect();
                web_page = warning(ui, false, &lines);
            }
            if let Some(anticheat) = &page.anticheat {
                let head = if anticheat.kernel { t!("Uses Kernel Level Anti-Cheat") } else { t!("Uses Anti-Cheat Software") };
                let stays = if around.anticheat_stays { format!(" - {}", t!("Requires manual removal after game uninstall")) } else { String::new() };
                warning(ui, !anticheat.kernel, &[Line::Head(head.to_owned()), Line::Text(format!("{}{stays}", anticheat.name))]);
            }
        });
        self.steam.game.access = open.then_some(id);
        if let Some((param, feature)) = go {
            let mut search = Search::default();
            search.pick(param, &feature.to_string(), true);
            self.steam_find(search);
        }
        if let Some(url) = web_page {
            crate::links::open_http(&url);
        }
    }

    /// Which languages the game has, in three columns. Those of the account come
    /// first, as on Steam's page.
    pub(super) fn language_table(&mut self, ui: &mut Ui, id: AppId, list: &[(String, bool)], page: &Page) {
        if list.is_empty() {
            return;
        }
        let whole = self.steam.game.languages == Some(id);
        // Both lists have one order. Without the second one it is not known what has subtitles.
        let known = page.languages.len() == list.len();
        let mut rows: Vec<(&str, i32, [bool; 3])> = list
            .iter()
            .enumerate()
            .map(|(i, (name, spoken))| match page.languages.get(i).filter(|_| known) {
                Some(has) => (name.as_str(), has.language, [has.interface, has.audio, has.subtitles]),
                None => (name.as_str(), -1, [true, *spoken, false]),
            })
            .collect();
        let own: Vec<i32> = self.steam.languages.iter().filter_map(|l| model::STEAM_LANGUAGES.iter().position(|n| n == l)).map(|n| n as i32).collect();
        rows.sort_by_key(|r| own.iter().position(|l| *l == r.1).unwrap_or(own.len()));
        dark(ui, 14.0, |ui| {
            let left = ui.max_rect().left();
            let columns = [(left + 172.5, t!("Interface|store")), (left + 249.5, t!("Full Audio")), (left + 325.5, t!("Subtitles|store"))];
            let columns = &columns[..if known { 3 } else { 2 }];
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 33.0), Sense::hover());
            let p = ui.painter();
            s::line(p, pos2(left, head.top() + 9.0), Align::Min, t!("Languages:"), w::font(12.0), web::GREY);
            for (x, name) in columns {
                s::line(p, pos2(*x, head.top() + 24.0), Align::Center, name, w::font(12.0), hex(0xb0aeac));
            }
            let shown = if whole { rows.len() } else { rows.len().min(5) };
            for (name, _, has) in &rows[..shown] {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                let p = ui.painter();
                p.hline(row.x_range(), row.top() + 0.5, Stroke::new(1.0, hex(0x4a4d52)));
                s::galley(p, row.left_center() + vec2(0.0, 0.5), Align::Min, web::cut(p, name, w::font(12.0), web::GREY, 140.0), web::GREY);
                for ((x, _), on) in columns.iter().zip(has) {
                    if *on {
                        web::tick(p, Rect::from_center_size(pos2(*x, row.center().y), vec2(9.0, 8.0)), 2.0, web::LINK);
                    }
                }
            }
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top() + 0.5, Stroke::new(1.0, hex(0x4a4d52)));
            if shown < rows.len() {
                ui.add_space(6.0);
                if web::link(ui, &t!("See all {n} supported languages", n = rows.len()), w::font(12.0), web::LINK).clicked() {
                    self.steam.game.languages = Some(id);
                }
            }
        });
    }

    /// Valve's word on the game on a Steam Deck.
    pub(super) fn deck_box(&mut self, ui: &mut Ui, t: &Theme, name: &str, page: &Page) {
        let (word, meaning) = match page.deck {
            3 => (t!("Verified|deck"), t!("Everything in this game works on Steam Deck, with its own controls and screen.")),
            2 => (t!("Playable|deck"), t!("This game runs on Steam Deck, but you may have to set up or work around a few things.")),
            1 => (t!("Unsupported|deck"), t!("This game, or a part of it, doesn't work on Steam Deck at the moment.")),
            _ => return,
        };
        ui.add_space(8.0);
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
        let title = s::capitals(ui.painter(), t!("Steam Deck Compatibility"), w::font(14.0), 0.42, Color32::WHITE);
        s::galley(ui.painter(), head.min + vec2(0.0, 13.0), Align::Min, title, Color32::WHITE);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        w::gradient(ui.painter(), rect, hex(0x16202c), hex(0x0e141c), true);
        deck_sign(ui, pos2(rect.left() + 20.0, rect.center().y), page.deck);
        s::line(ui.painter(), pos2(rect.left() + 38.0, rect.center().y), Align::Min, word, w::font(14.0), web::TEXT);
        let label = t!("Learn more|deck");
        let wide = (ui.painter().layout_no_wrap(label.to_owned(), w::font(14.0), Color32::WHITE).size().x + 24.0).round();
        let button = Rect::from_min_size(pos2(rect.right() - 10.0 - wide, rect.top() + 10.0), vec2(wide, 28.0));
        let resp = web::spot(ui, "deck", button, label);
        ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(s::BLUE, hex(0x47bfff), web::over(ui, &resp)));
        s::line(ui.painter(), button.center(), Align::Center, label, w::font(14.0), Color32::WHITE);
        if resp.clicked() {
            self.steam.game.deck = true;
        }
        ui.add_space(12.0);
        if self.steam.game.deck && deck_dialog(ui.ctx(), t, name, page, word, meaning) {
            self.steam.game.deck = false;
        }
    }

    /// The class of the game at an age board, and what players can do in it.
    pub(super) fn rating_box(&mut self, ui: &mut Ui, page: &Page) {
        let elements: Vec<&str> = page.interactive.iter().filter_map(|e| Some(match e {
            1 => t!("In-Game Purchases|rating"),
            3 => t!("In-Game Chat|rating"),
            4 => t!("Online Interactivity|rating"),
            _ => return None,
        })).collect();
        if page.rating.is_none() && elements.is_empty() {
            return;
        }
        let grey = hex(0xacb2b8);
        dark(ui, 16.0, |ui| {
            if let Some(rating) = &page.rating {
                let top = ui.cursor().min;
                let mut reasons = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().with_min_x(top.x + 72.0)).layout(Layout::top_down(Align::Min)));
                reasons.spacing_mut().item_spacing = Vec2::ZERO;
                for reason in &rating.reasons {
                    web::paragraph(&mut reasons, reason, w::font(13.0), 17.0, grey, 0);
                }
                if !elements.is_empty() {
                    reasons.add_space(8.0);
                    interactive(&mut reasons, &elements);
                }
                let sign = Rect::from_min_size(top, vec2(60.0, 73.0));
                let shown = rating.image.as_ref().is_some_and(|url| {
                    let there = w::image_state(ui, url) != w::ImageState::Missing;
                    w::paint_contain(ui, sign, url, Align2::LEFT_TOP);
                    there
                });
                if !shown {
                    s::line(ui.painter(), sign.center(), Align::Center, &rating.class, w::font_bold(24.0), Color32::WHITE);
                }
                if let Some(url) = &rating.site
                    && web::spot(ui, "rating", sign, &rating.class).clicked()
                {
                    crate::links::open_http(url);
                }
                ui.add_space((reasons.min_rect().height()).max(73.0) + 14.0);
                let board = match rating.board {
                    1 => "ESRB",
                    2 => "PEGI",
                    _ => "",
                };
                if !board.is_empty() {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                    s::line(ui.painter(), row.left_center(), Align::Min, &t!("Rating for: {board}", board = board), w::font(12.0), grey);
                }
            } else {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
                s::line(ui.painter(), row.min + vec2(0.0, 10.0), Align::Min, t!("Content|rating"), w::font_bold(16.0), Color32::WHITE);
                interactive(ui, &elements);
            }
        });
    }

    pub(super) fn achievement_box(&mut self, ui: &mut Ui, id: AppId, d: &Details) {
        let (total, list) = &d.achievements;
        if list.is_empty() {
            return;
        }
        let mut open = false;
        dark(ui, 16.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            s::line(ui.painter(), head.min + vec2(0.0, 8.0), Align::Min, t!("Steam Achievements"), w::font(12.0), hex(0xacb2b8));
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
            let tile = |i: usize| Rect::from_min_size(pos2((row.left() + (row.width() - 66.0) / 4.0 * i as f32).round(), row.top()), Vec2::splat(66.0));
            for (i, (name, picture)) in list.iter().take(4).enumerate() {
                let resp = web::spot(ui, ("achievement", i), tile(i), name);
                w::paint_cover(ui, tile(i), picture, web::SQUARE);
                open |= resp.on_hover_text(name).clicked();
            }
            open |= all_tile(ui, "achievements", tile(4), &t!("View all ({n})", n = web::count(*total)));
        });
        if open {
            crate::links::open_http(&format!("https://steamcommunity.com/stats/{id}/achievements/"));
        }
    }

    /// The site of the game and its places elsewhere, then what Steam has about it.
    pub(super) fn game_links(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId, d: &Details, page: &Page) {
        let mut to = None;
        let mut entry = |ui: &mut Ui, key: &str, name: &str, glyph: Option<glyphs::Glyph>, out: bool| {
            // Those with a glyph are one point higher.
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), if glyph.is_some() { 28.0 } else { 27.0 }), Sense::hover());
            let row = row.with_max_y(row.bottom() - 2.0);
            let resp = web::spot(ui, ("link", key), row, name);
            let k = web::over(ui, &resp);
            ui.painter().rect_filled(row, web::SQUARE, w::mix(hex(0x16242f), web::LINK, k));
            let ink = w::mix(web::LINK, Color32::WHITE, k);
            let mut x = row.left() + 8.0;
            if let Some(glyph) = glyph {
                glyphs::paint(ui, Rect::from_center_size(pos2(x + 6.0, row.center().y), Vec2::splat(11.0)), glyph, Color32::WHITE);
                x += 20.0;
            }
            let end = s::line(ui.painter(), pos2(x, row.center().y), Align::Min, name, w::font(12.0), ink).right();
            if out {
                leaves(ui.painter(), pos2(end + 3.0, row.center().y), Color32::WHITE);
            }
            if resp.clicked() {
                to = Some(key.to_owned());
            }
        };
        if let Some(url) = &d.website {
            entry(ui, url, t!("Visit the website"), None, true);
        }
        for (kind, url) in &page.links {
            if let Some((name, glyph)) = site(*kind) {
                entry(ui, url, name, Some(glyph), true);
            }
        }
        for (url, name, out) in [(&page.manual, t!("View the manual"), true), (&page.privacy, t!("View privacy policy"), true), (&page.stats, t!("View stats|store"), false)] {
            if let Some(url) = url {
                entry(ui, url, name, None, out);
            }
        }
        for (key, name) in [("updates", t!("View update history")), ("news", t!("Read related news")), ("discussions", t!("View discussions")), ("groups", t!("Find Community Groups"))] {
            entry(ui, key, name, None, false);
        }
        match to.as_deref() {
            None => {}
            Some("updates" | "news") => ctx.navigate("hub", Some(format!("{id}/news"))),
            Some("discussions") => ctx.navigate("discussions", Some(id.to_string())),
            Some("groups") => {
                crate::links::open_http(&crate::links::with_query("https://steamcommunity.com/actions/Search", &[("T", "ClanAccount"), ("K", &d.name)]));
            }
            Some(url) => {
                crate::links::open_http(url);
            }
        }
    }

    /// The button for the small frame that shows the game on another site.
    pub(super) fn embed_box(&mut self, ui: &mut Ui, ctx: &mut Ctx, id: AppId) {
        dark(ui, 16.0, |ui| {
            if web::button(ui, t!("Embed|store"), Look::Tint).on_hover_text(t!("Copies the HTML code of Steam's frame for this game")).clicked() {
                ui.ctx().copy_text(format!(r#"<iframe src="https://store.steampowered.com/widget/{id}/" frameborder="0" width="646" height="190"></iframe>"#));
                ctx.toast(t!("Copied!"));
            }
        });
    }

    pub(super) fn metacritic_box(&mut self, ui: &mut Ui, score: u32, url: Option<&str>) {
        dark(ui, 16.0, |ui| {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let block = Rect::from_min_size(row.min, Vec2::splat(50.0));
            let color = if score >= 75 { hex(0x66cc33) } else if score >= 50 { hex(0xffcc33) } else { hex(0xff0000) };
            ui.painter().rect_filled(block, web::SQUARE, color);
            s::line(ui.painter(), block.center(), Align::Center, &score.to_string(), w::font(25.0), Color32::WHITE);
            let x = block.right() + 12.0;
            let y = if url.is_some() { row.top() + 17.0 } else { row.center().y };
            s::line(ui.painter(), pos2(x, y), Align::Min, "metacritic", w::font_bold(26.0), Color32::WHITE);
            if let Some(url) = url {
                let resp = web::link_at(ui, "critics", pos2(x, row.top() + 39.0), t!("Read Critic Reviews"), w::font(12.0), Color32::WHITE);
                leaves(ui.painter(), pos2(resp.rect.right() + 3.0, row.top() + 39.0), web::LINK);
                if resp.clicked() {
                    crate::links::open_http(url);
                }
            }
        });
    }

    /// Steam's awards, and those that its makers show as pictures.
    pub(super) fn awards_box(&mut self, ui: &mut Ui, t: &Theme, id: AppId, around: &Around) {
        let own = self.steam.game.now.texts.as_ref().filter(|x| x.id == id).and_then(|x| x.awards.clone());
        if around.awards.is_empty() && own.is_none() {
            return;
        }
        dark(ui, 0.0, |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
            s::line(ui.painter(), head.min + vec2(0.0, 23.0), Align::Min, t!("Awards|store"), w::font(12.0), web::GREY);
            self.folded(ui, (id, "awards"), 400.0, hex(0x0a1017), |store, ui| {
                for award in &around.awards {
                    steam_award(ui, award);
                    ui.add_space(20.0);
                }
                if let Some(own) = &own {
                    // The first picture stands at the top of the box.
                    ui.add_space(if around.awards.is_empty() { -7.0 } else { 0.0 });
                    let (rt, films) = (store.rt.clone(), &mut store.steam.game.films);
                    if let Some(url) = text::show(ui, t, &rt, films, own, text::Look::BODY) {
                        crate::links::open_link(&url);
                    }
                }
            });
            ui.add_space(16.0);
        });
    }
}

/// What players can do in the game that no board looks at.
fn interactive(ui: &mut Ui, elements: &[&str]) {
    web::paragraph(ui, t!("Includes Interactive Elements"), w::font(13.0), 17.0, hex(0x636b74), 1);
    web::paragraph(ui, &elements.join(", "), w::font(13.0), 17.0, hex(0xacb2b8), 0);
}

/// The filter that finds games with a feature, and its value: some are kinds of
/// play, and the one for VR has numbers of its own.
fn filter_of(feature: u32) -> (&'static str, u32) {
    match feature {
        1 | 2 | 9 | 24 | 27 | 36..=39 | 47..=49 => ("category3", feature),
        54 => ("vrsupport", 401),
        31 | 53 => ("vrsupport", 402),
        _ => ("category2", feature),
    }
}

fn deck_sign(ui: &Ui, center: Pos2, class: u32) {
    let p = ui.painter();
    match class {
        3 => {
            p.circle_filled(center, 9.0, hex(0x59bf40));
            web::tick(p, Rect::from_center_size(center, vec2(9.0, 7.5)), 2.4, hex(0x0e141c));
        }
        2 => {
            p.circle_filled(center, 9.0, hex(0xffc82c));
            s::line(p, center, Align::Center, "i", w::font_bold(13.0), hex(0x0e141c));
        }
        _ => {
            let line = Stroke::new(2.2, hex(0xc6d4df));
            p.circle_stroke(center, 8.0, line);
            p.line_segment([center - Vec2::splat(5.6), center + Vec2::splat(5.6)], line);
        }
    }
}

/// What Valve found when it tested the game on a Steam Deck. True when it was closed.
fn deck_dialog(ctx: &egui::Context, _: &Theme, name: &str, page: &Page, word: &str, meaning: &str) -> bool {
    let mut close = false;
    let shown = w::modal(ctx, egui::Id::unique("steam-store-deck")).show(ctx, |ui| {
        ui.set_width(s::dialog_width(ctx, 560.0));
        s::dialog_title(ui, t!("Steam Deck Compatibility"), false);
        s::dialog_text(ui, &t!("Valve tested {name} on Steam Deck. Result: {class}. {meaning}", name = name, class = word, meaning = meaning));
        let tests: Vec<(u32, String)> = page.deck_tests.iter().filter_map(|(sign, name)| Some((*sign, i18n::tr_dyn(DECK_TESTS.iter().find(|t| t.0 == name)?.1)))).collect();
        if !tests.is_empty() {
            ui.add_space(12.0);
            for (sign, text) in tests {
                let row = ui.available_rect_before_wrap();
                let galley = wrapped(ui, &text, w::font(14.0), 20.0, Color32::WHITE, row.width() - 28.0);
                let (row, _) = ui.allocate_exact_size(vec2(row.width(), galley.size().y + 8.0), Sense::hover());
                // Steam's number for what stands before a line: 4 a tick, 3 a note, 2 a stop.
                deck_sign(ui, pos2(row.left() + 9.0, row.top() + 13.0), sign.saturating_sub(1));
                ui.painter().galley(row.min + vec2(28.0, 4.0), galley, Color32::WHITE);
            }
        }
        if s::dialog_buttons(ui, &[(t!("Close"), s::Look::Blue, true)]).is_some() {
            close = true;
        }
    });
    close || shown.should_close()
}

/// What the game won at the Steam Awards of one year.
fn steam_award(ui: &mut Ui, award: &store::page::Award) {
    let wide = ui.available_width();
    let room = wide - 22.0 - 80.0;
    let titles: Vec<_> = award
        .titles
        .iter()
        .map(|title| {
            // Long ones are smaller, as on Steam's page.
            let size = if title.chars().count() > 20 { 16.0 } else { 22.0 };
            let format = egui::TextFormat { extra_letter_spacing: 1.0, line_height: Some(24.0), ..egui::TextFormat::simple(w::font_medium(size), Color32::WHITE) };
            let mut job = egui::text::LayoutJob::single_section(title.to_uppercase(), format);
            job.wrap.max_width = room;
            ui.painter().layout_job(job)
        })
        .collect();
    let high = (82.0 + titles.iter().map(|g| g.size().y + 6.0).sum::<f32>() + 14.0).max(150.0);
    let (rect, _) = ui.allocate_exact_size(vec2(wide, high), Sense::hover());
    let resp = web::spot(ui, ("award", award.year), rect, t!("The Steam Awards"));
    let p = ui.painter();
    p.rect_filled(rect, web::SQUARE, hex(0x232f8c));
    w::gradient(p, rect.shrink(2.0), hex(0x0c1a86), hex(0x1a4ec4), true);
    let left = rect.left() + 22.0;
    let title = s::galley(p, pos2(left, rect.top() + 29.0), Align::Min, p.layout_no_wrap(t!("The Steam Awards").to_uppercase(), w::font_bold(16.0), Color32::WHITE), Color32::WHITE);
    s::line(p, pos2(title.right() + 5.0, rect.top() + 29.0), Align::Min, &award.year.to_string(), w::font(13.0), hex(0xdce0e4));
    let word = p.layout_no_wrap(t!("Winner|award").to_uppercase(), w::font_bold(16.0), Color32::BLACK);
    let flag = Rect::from_min_size(pos2(left, rect.top() + 48.0), vec2(word.size().x + 12.0, 24.0));
    p.rect_filled(flag, web::SQUARE, Color32::WHITE);
    s::galley(p, flag.center(), Align::Center, word, Color32::BLACK);
    let mut y = rect.top() + 82.0;
    for galley in titles {
        let high = galley.size().y;
        p.galley(pos2(left, y), galley, Color32::WHITE);
        y += high + 6.0;
    }
    if let Some(trophy) = &award.trophy {
        w::paint_contain(ui, Rect::from_min_max(pos2(rect.right() - 76.0, rect.top() + 16.0), pos2(rect.right() - 8.0, rect.bottom() - 12.0)), trophy, Align2::RIGHT_CENTER);
    }
    if resp.clicked() {
        crate::links::open_http(&format!("https://store.steampowered.com/steamawards/{}", award.year));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::page::{Anticheat, Rating, Support};

    fn has(texts: &[(Rect, String)], text: &str) -> bool {
        texts.iter().any(|t| t.1 == text)
    }

    /// The texts of a box that is as wide as the right column.
    fn boxed(bench: &mut Bench, click: Option<Pos2>, mut add: impl FnMut(&mut Store, &mut Ui, &Theme, &mut Ctx)) -> Vec<(Rect, String)> {
        let draw = |store: &mut Store, ui: &mut Ui, t: &Theme, ctx: &mut Ctx| {
            let mut side = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, vec2(RIGHT, 1200.0))).layout(Layout::top_down(Align::Min)));
            side.spacing_mut().item_spacing = Vec2::ZERO;
            add(store, &mut side, t, ctx);
        };
        match click {
            Some(at) => bench.click(at, draw).1,
            None => bench.frame(draw).1,
        }
    }

    #[test]
    fn features_stand_in_steams_groups_and_lead_to_a_search() {
        let names = [(2, "Single-player"), (28, "Full controller support"), (55, "DualShock"), (57, "DualSense"), (58, "DualSense"), (22, "Steam Achievements"), (79, "Save Anytime"), (69, "Stereo Sound")];
        let game = Details { categories: names.map(|(id, name)| (id, name.to_owned())).into(), ..Default::default() };
        let page = Page {
            drm: Some("Denuvo".into()),
            account: Some(("Account".into(), true)),
            agreements: vec![("Game EULA".into(), "https://store.steampowered.com//eula/1".into())],
            anticheat: Some(Anticheat { name: "BattlEye".into(), kernel: true }),
            ..Default::default()
        };
        let around = Around { anticheat_stays: true, ..Default::default() };
        let mut bench = Bench::new();
        let draw = |bench: &mut Bench, click| boxed(bench, click, |store, ui, _, _| store.features(ui, 1, &game, &page, &around));
        let texts = draw(&mut bench, None);
        for text in ["Single-player", "Steam Achievements", "Accessibility Features (2)", "Full controller support", "Xbox Controllers", "DualShock Controllers (USB only)", "DualSense Controllers"] {
            assert!(has(&texts, text), "{text}: {texts:?}");
        }
        for text in ["Incorporates 3rd-party DRM: Denuvo", "Requires 3rd-Party Account: Account (Supports Linking to Steam Account)", "Game EULA", "Uses Kernel Level Anti-Cheat", "BattlEye - Requires manual removal after game uninstall"] {
            assert!(has(&texts, text), "{text}: {texts:?}");
        }
        // Those for accessibility are folded, under the names of their groups.
        assert!(!has(&texts, "Save Anytime"));
        let at = |texts: &[(Rect, String)], text: &str| texts.iter().find(|t| t.1 == text).unwrap().0;
        assert_eq!(at(&texts, "Steam Achievements").top() - at(&texts, "Single-player").top(), 28.0);
        let place = at(&texts, "Accessibility Features (2)").center();
        let texts = draw(&mut bench, Some(place));
        assert!(has(&texts, "Gameplay") && has(&texts, "Save Anytime") && has(&texts, "Audio") && !has(&texts, "Visual"), "{texts:?}");
        let place = at(&texts, "Save Anytime").center();
        draw(&mut bench, Some(place));
        assert_eq!(bench.store.nav_out, Some(Some("results:accessibility=79".into())));
        // Steam's page has one row for VR, and its filter other numbers.
        for (list, name, address) in [(&[(54, "VR Only"), (31, "VR")][..], "VR Only", "results:vrsupport=401"), (&[(31, "VR"), (53, "VR Supported")], "VR Supported", "results:vrsupport=402")] {
            let game = Details { categories: list.iter().map(|(id, name)| (*id, (*name).to_owned())).collect(), ..Default::default() };
            let mut bench = Bench::new();
            let draw = |bench: &mut Bench, click| boxed(bench, click, |store, ui, _, _| store.features(ui, 1, &game, &Page::default(), &around));
            let texts = draw(&mut bench, None);
            let rows: Vec<_> = texts.iter().filter(|t| t.1.starts_with("VR")).collect();
            assert!(rows.len() == 1 && rows[0].1 == name, "{texts:?}");
            draw(&mut bench, Some(rows[0].0.center()));
            assert_eq!(bench.store.nav_out, Some(Some(address.into())));
        }
        // Nothing is known: no empty box.
        assert!(boxed(&mut Bench::new(), None, |store, ui, _, _| store.features(ui, 1, &Details::default(), &Page::default(), &around)).is_empty());
    }

    #[test]
    fn the_languages_of_the_account_come_first() {
        let list = [("English", true), ("French", false), ("Italian", false), ("German", false), ("Greek", false), ("Thai", false)].map(|(name, spoken)| (name.to_owned(), spoken));
        let support = |language, audio, subtitles| Support { language, interface: true, audio, subtitles };
        let page = Page { languages: vec![support(0, true, true), support(2, false, true), support(3, false, false), support(1, false, false), support(24, false, false), support(9, false, true)], ..Default::default() };
        let mut bench = Bench::new();
        bench.store.steam.languages = vec!["thai".into(), "french".into()];
        let draw = |bench: &mut Bench, page: &Page, click| boxed(bench, click, |store, ui, _, _| store.language_table(ui, 1, &list, page));
        let texts = draw(&mut bench, &page, None);
        let names: Vec<&str> = texts.iter().map(|t| t.1.as_str()).filter(|t| list.iter().any(|l| l.0 == *t)).collect();
        assert_eq!(names, ["Thai", "French", "English", "Italian", "German"]);
        assert!(has(&texts, "Subtitles"));
        let more = texts.iter().find(|t| t.1 == "See all 6 supported languages").unwrap().0.center();
        assert!(has(&draw(&mut bench, &page, Some(more)), "Greek"));
        // Without Steam's list the column of the subtitles would be a guess.
        let texts = draw(&mut bench, &Page::default(), None);
        assert!(!has(&texts, "Subtitles") && has(&texts, "Full Audio"));
    }

    #[test]
    fn valves_test_is_told_in_words() {
        let tests = vec![(4, "InterfaceTextIsLegible".to_owned()), (3, "LauncherInteractionIssues".to_owned()), (4, "SomethingNew".to_owned())];
        let page = Page { deck: 2, deck_tests: tests, ..Default::default() };
        let mut bench = Bench::new();
        let draw = |bench: &mut Bench, page: &Page, click| boxed(bench, click, |store, ui, t, _| store.deck_box(ui, t, "Game", page));
        let texts = draw(&mut bench, &page, None);
        assert!(has(&texts, "STEAM DECK COMPATIBILITY") && has(&texts, "Playable"), "{texts:?}");
        let more = texts.iter().find(|t| t.1 == "Learn more").unwrap().0.center();
        draw(&mut bench, &page, Some(more));
        let texts = draw(&mut bench, &page, None);
        assert!(has(&texts, "The text in the game is easy to read on Steam Deck") && texts.iter().any(|t| t.1.starts_with("Valve tested Game on Steam Deck. Result: Playable. ")), "{texts:?}");
        // Not tested: nothing is said.
        assert!(draw(&mut Bench::new(), &Page::default(), None).is_empty());
    }

    #[test]
    fn a_rating_names_its_board() {
        let rating = Rating { board: 2, class: "16".into(), reasons: vec!["Violence".into(), "In-Game Purchases".into()], ..Default::default() };
        let page = Page { rating: Some(rating), interactive: vec![1, 2, 4], ..Default::default() };
        let texts = boxed(&mut Bench::new(), None, |store, ui, _, _| store.rating_box(ui, &page));
        for text in ["16", "Violence", "Rating for: PEGI", "Includes Interactive Elements", "In-Game Purchases, Online Interactivity"] {
            assert!(has(&texts, text), "{text}: {texts:?}");
        }
        assert!(!has(&texts, "Content"));
        let page = Page { interactive: vec![3], ..Default::default() };
        assert!(has(&boxed(&mut Bench::new(), None, |store, ui, _, _| store.rating_box(ui, &page)), "Content"));
        assert!(boxed(&mut Bench::new(), None, |store, ui, _, _| store.rating_box(ui, &Page::default())).is_empty());
    }
}
