//! Steam Support in the Steam interface: a child module of
//! `builtin::support`. The front has Steam's list of topics; the fixes that
//! Aurora can do itself stand on the page of a game. Every request to Steam
//! Support is made on its own page.

use super::*;
use crate::steam::web_parts as parts;
use crate::steam::web_style as web;
use egui::{Color32, Response, Vec2};
use ui::steam_style::{self as s, hex};

/// The page is 950 wide, its lists 712.
const WIDE: f32 = 950.0;
const LIST: f32 = 712.0;
const ROW: Color32 = hex(0x445468);
const BLUE: Color32 = hex(0x5eafde);

impl Support {
    /// The page in Steam's form. `false`: another theme.
    pub(super) fn steam_page(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx) -> bool {
        if !ui::steam(t) {
            return false;
        }
        w::page_scroll(ui, egui::ScrollArea::vertical().id_salt(("steam-support", self.game, &self.open_ticket)).auto_shrink([false, false])).show(ui, |ui| {
            let top = ui.cursor().top();
            ground(ui);
            w::centered(ui, WIDE, 20.0, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 71.0), Sense::hover());
                let home = web::link_at(ui, "support-home", head.min + vec2(0.0, 37.0), t!("Steam Support"), s::font_light(24.0), Color32::WHITE);
                if home.clicked() {
                    (self.game, self.open_ticket) = (None, None);
                }
                if let Some(id) = self.open_ticket.clone() {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    self.conversation(ui, t, ctx, &id);
                } else if let Some(app) = self.game {
                    self.steam_game(ui, ctx, app);
                } else {
                    self.steam_topics(ui, ctx);
                }
                web::end(ui, top, 60.0);
            });
        });
        true
    }

    fn steam_topics(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        question(ui, t!("What do you need help with?"));
        self.steam_requests(ui, ctx);
        // The games played last, or those with the words from the field at the end.
        let words = self.search.trim().to_lowercase();
        let mut games = crate::builtin::entries(ctx.state, ctx.local);
        games.retain(|e| words.is_empty() || e.name.to_lowercase().contains(&words));
        let played = ctx.state.player_games.get(&ctx.state.steam_id).and_then(|r| r.as_ref().ok());
        let played: std::collections::HashMap<AppId, (u64, u64)> = played.into_iter().flatten().map(|g| (g.app_id, (g.last_played.unwrap_or(0), g.playtime_2weeks))).collect();
        // The day it was played, here or on another computer, then the minutes of two weeks.
        games.sort_by_cached_key(|e| {
            let (day, minutes) = played.get(&e.app_id).copied().unwrap_or_default();
            std::cmp::Reverse((e.installed.and_then(|g| g.last_played).unwrap_or(0).max(day), minutes))
        });
        let shown: Vec<(AppId, String, Option<String>)> = games.iter().take(4).map(|e| (e.app_id, e.name.to_owned(), e.owned.and_then(|o| o.icon.as_ref()).map(|hash| art::icon(e.app_id, hash)))).collect();
        if !shown.is_empty() {
            label(ui, if words.is_empty() { t!("Recent products") } else { t!("Products") });
            for (app, name, icon) in shown {
                let row = row(ui, &name, 44.0);
                let picture = Rect::from_min_size(row.rect.min + vec2(7.0, 6.0), Vec2::splat(32.0));
                let header = art::header(app);
                w::paint_cover_first(ui, picture, &[icon.as_deref().unwrap_or(&header), &header], CornerRadius::ZERO);
                s::galley(ui.painter(), row.rect.left_center() + vec2(47.0, 0.0), Align::Min, web::cut(ui.painter(), &name, w::font(15.0), Color32::WHITE, LIST - 90.0), Color32::WHITE);
                if row.clicked() {
                    self.game = Some(app);
                }
                ui.add_space(10.0);
            }
            rule(ui);
        }
        for (title, path) in [
            (t!("Games, Software, etc."), "HelpWithGame"),
            (t!("Purchases"), "HelpWithPurchase"),
            (t!("My Account"), "HelpWithAccount"),
            (t!("Trading, Gifting, Market and Steam Points"), "HelpWithEcon"),
            (t!("Steam Client"), "HelpWithSteam"),
            (t!("Steam Community"), "HelpWithCommunity"),
            (t!("Steam Hardware"), "HelpWithSteamHardware"),
        ] {
            topic(ui, title, path);
        }
        rule(ui);
        topic(ui, t!("I have charges from Steam that I didn't make"), "HelpWithUnknownCharges");
        ui.add_space(54.0);
        // The search over everything, as large as Steam's.
        let (field, _) = ui.allocate_exact_size(vec2(LIST, 54.0), Sense::hover());
        ui.painter().rect_filled(field, CornerRadius::ZERO, Color32::BLACK);
        ui.painter().rect_filled(field.shrink(1.0), CornerRadius::ZERO, hex(0x324965));
        let hint = egui::RichText::new(t!("Search for issues, features, games")).font(s::font_light(24.0)).italics();
        let edit = egui::TextEdit::singleline(&mut self.search).id(egui::Id::unique("steam-support-search")).hint_text(hint).font(s::font_light(24.0)).text_color(Color32::WHITE);
        let edit = edit.frame(egui::Frame::NONE).margin(Margin::ZERO).align(Align2::CENTER_CENTER).desired_width(field.width() - 30.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(field.shrink2(vec2(15.0, 2.0))));
        child.visuals_mut().weak_text_color = Some(hex(0x7a8796));
        let resp = child.put(field.shrink2(vec2(15.0, 2.0)), edit);
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.search.trim().is_empty() {
            crate::links::open_http(&crate::links::with_query("https://help.steampowered.com/wizard/HelpSearch", &[("query", self.search.trim())]));
        }
    }

    /// The box over the topics: the requests to Steam Support, or how to sign in.
    fn steam_requests(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let list = match &ctx.state.support_tickets {
            Some(Ok(list)) => &list[..],
            _ => &[],
        };
        let signed_in = ctx.state.steam_id != 0;
        let high = if signed_in && !list.is_empty() { 60.0 + 44.0 * list.len().min(3) as f32 } else { 133.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(LIST, high), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(51));
        if signed_in && !list.is_empty() {
            s::line(ui.painter(), rect.min + vec2(14.0, 22.0), Align::Min, &t!("Your support requests").to_uppercase(), w::font(13.0), BLUE);
            let mut open = None;
            for (i, ticket) in list.iter().take(3).enumerate() {
                let line = Rect::from_min_size(rect.min + vec2(14.0, 40.0 + 44.0 * i as f32), vec2(LIST - 28.0, 40.0));
                let resp = web::spot(ui, ("ticket", i), line, &ticket.title);
                ui.painter().rect_filled(line, CornerRadius::ZERO, w::mix(hex(0x2d3d50), hex(0x3d5068), web::over(ui, &resp)));
                let state = s::line(ui.painter(), line.right_center() - vec2(12.0, 0.0), Align::Max, &ticket.status, w::font(12.0), if ticket.open { hex(0x8bc53f) } else { web::GREY }).left();
                let text = format!("{}  ·  {}", ticket.title, ticket.updated);
                s::galley(ui.painter(), line.left_center() + vec2(12.0, 0.0), Align::Min, web::cut(ui.painter(), &text, w::font(14.0), web::TEXT, state - line.left() - 30.0), web::TEXT);
                if resp.clicked() {
                    open = Some((ticket.id.clone(), ticket.url.clone()));
                }
            }
            if let Some((id, url)) = open {
                if !ctx.state.support_messages.contains_key(&id) {
                    ctx.send(Command::LoadSupportTicket { id: id.clone(), url });
                }
                self.open_ticket = Some(id);
            }
        } else {
            let words = if signed_in { t!("You have no open requests with Steam Support. Choose a topic below to find help or to write to it.") } else { t!("Sign in to your Steam account to review purchases, account status, and get personalized help.") };
            let mut job = egui::text::LayoutJob::single_section(words.to_owned(), egui::TextFormat { line_height: Some(19.0), ..egui::TextFormat::simple(s::font_light(13.0), web::TEXT) });
            job.wrap.max_width = LIST - 28.0;
            job.halign = Align::Center;
            let text = ui.painter().layout_job(job);
            ui.painter().galley(pos2(rect.center().x, rect.top() + 24.0), text, web::TEXT);
            for (i, (label, url, fill)) in [(t!("Help requests on Steam"), format!("{HELP}HelpRequests"), hex(0x67c1f5)), (t!("Help, I can't sign in"), format!("{HELP}HelpWithLogin"), hex(0x2d3d50))].into_iter().enumerate() {
                let button = Rect::from_min_size(rect.min + vec2(101.5 + 277.0 * i as f32, 77.0), vec2(232.0, 32.0));
                let resp = web::spot(ui, ("support-button", i), button, label);
                ui.painter().rect_filled(button, CornerRadius::same(2), w::mix(fill, Color32::WHITE, 0.15 * web::over(ui, &resp)));
                s::galley(ui.painter(), button.center(), Align::Center, web::cut(ui.painter(), label, s::font_light(15.0), Color32::WHITE, 220.0), Color32::WHITE);
                if resp.on_hover_text(crate::links::where_it_opens()).clicked() {
                    crate::links::open_http(&url);
                }
            }
        }
        ui.add_space(30.0);
    }

    /// Help with one game: what Aurora can do, then what Steam Support does.
    fn steam_game(&mut self, ui: &mut Ui, ctx: &mut Ctx, app: AppId) {
        let game = ctx.local.games.iter().find(|g| g.app_id == app).cloned();
        let name = ctx.state.app_name(app).map(String::from).or_else(|| game.as_ref().map(|g| g.name.clone())).unwrap_or_else(|| app.to_string());
        if parts::crumbs(ui, &[(t!("Home|support"), false), (&name, true)], web::TEXT) == Some(0) {
            self.game = None;
        }
        ui.add_space(16.0);
        let (head, _) = ui.allocate_exact_size(vec2(LIST, 100.0), Sense::hover());
        ui.painter().rect_filled(head, CornerRadius::ZERO, Color32::from_black_alpha(51));
        let picture = Rect::from_min_size(head.min + vec2(14.0, 15.0), vec2(184.0, 69.0));
        w::paint_cover(ui, picture, &art::header(app), CornerRadius::ZERO);
        let x = picture.right() + 16.0;
        s::galley(ui.painter(), pos2(x, head.top() + 36.0), Align::Min, web::cut(ui.painter(), &name, s::font_light(22.0), Color32::WHITE, head.right() - x - 12.0), Color32::WHITE);
        let under = game.as_ref().map_or(t!("Not installed").to_owned(), |g| t!("Installed · {time} played", time = ui::playtime(g.playtime_minutes.unwrap_or(0))));
        s::line(ui.painter(), pos2(x, head.top() + 64.0), Align::Min, &under, w::font(13.0), web::GREY);
        ui.add_space(24.0);
        question(ui, t!("What issue are you having with this product?"));
        label(ui, t!("Fix it here"));
        let act = |ui: &mut Ui, title: &str| {
            let row = row(ui, title, 44.0);
            s::line(ui.painter(), row.rect.left_center() + vec2(14.0, 0.0), Align::Min, title, w::font(15.0), Color32::WHITE);
            ui.add_space(10.0);
            row.clicked()
        };
        if let Some(game) = &game {
            for (title, what) in [(t!("Verify game files"), "verify"), (t!("Check for updates"), "update"), (t!("Reset launch options"), "resetargs"), (t!("Reinstall the game"), "uninstall")] {
                if act(ui, title) {
                    ctx.navigate("library", Some(format!("{what}:{app}")));
                }
            }
            if act(ui, t!("Open the game's folder")) {
                local::open_folder(&game.install_dir);
            }
        } else if act(ui, t!("Install the game")) {
            ctx.navigate("library", Some(format!("install:{app}")));
        }
        if act(ui, t!("Ask the community")) {
            ctx.navigate("discussions", Some(app.to_string()));
        }
        // A free game can be given up here. For one that was paid for only Steam Support does it.
        let free = crate::builtin::library::removal_offered(ctx.state, app) != model::Removal::No;
        let remove = t!("I want to permanently remove this game from my account");
        if free && act(ui, remove) {
            ctx.navigate("library", Some(format!("give-up:{app}")));
        }
        rule(ui);
        label(ui, t!("Contact Steam Support"));
        topic(ui, t!("I would like a refund"), &format!("HelpWithGame/?appid={app}"));
        if !free && ctx.state.apps.as_ref().is_some_and(|a| a.contains_key(&app)) {
            topic(ui, remove, &format!("HelpWithGame/?appid={app}"));
        }
        topic(ui, t!("Other problems with this game"), &format!("HelpWithGame/?appid={app}"));
    }
}

/// The night blue behind the page: lit at the top right, dark at the sides.
fn ground(ui: &Ui) {
    let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 1300.0));
    ui.painter().rect_filled(ui.clip_rect(), CornerRadius::ZERO, hex(0x1a2838));
    ui.painter().add(s::shaded(area, 12, 8, 0.0, |at| {
        let (x, y) = ((at.x - area.left()) / area.width(), (at.y - area.top()) / area.height());
        let top = w::mix(hex(0x0d1e31), hex(0x1e2d40), x);
        let base = w::mix(top, hex(0x1a2838), (y * 1.4).min(1.0));
        w::mix(base, hex(0x121a24), 0.75 * ((x - 0.5).abs() * 2.0).powi(6))
    }));
}

/// The question over a list, in thin blue.
fn question(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
    s::line(ui.painter(), rect.min + vec2(0.0, 14.5), Align::Min, text, s::font_light(20.0), BLUE);
}

fn label(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(LIST, 30.0), Sense::hover());
    s::line(ui.painter(), rect.min + vec2(0.0, 10.0), Align::Min, &text.to_uppercase(), s::font_light(14.0), BLUE);
}

/// The line between two parts of a list.
fn rule(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(LIST, 19.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.top() + 4.5, Stroke::new(1.0, hex(0x3b718d)));
}

/// A row to click on, with a small arrow at its right. Its words are the caller's.
fn row(ui: &mut Ui, name: &str, height: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(LIST, height), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, name));
    let k = web::over(ui, &resp);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, w::mix(ROW, hex(0x5b7594), k));
    let c = rect.right_center() - vec2(21.0, 0.0);
    ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-3.5, -6.5), c + vec2(4.0, 0.0), c + vec2(-3.5, 6.5)], hex(0xaab4bf), Stroke::NONE));
    s::focus(ui, &resp, rect, CornerRadius::ZERO);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A topic that opens Steam Support's own page.
fn topic(ui: &mut Ui, title: &str, path: &str) {
    let row = row(ui, title, 64.0);
    s::line(ui.painter(), row.rect.left_center() + vec2(14.0, 0.0), Align::Min, title, w::font(15.0), Color32::WHITE);
    if row.on_hover_text(crate::links::where_it_opens()).clicked() {
        crate::links::open_http(&format!("{HELP}{path}"));
    }
    ui.add_space(10.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_topic_is_712_wide_and_64_high() {
        let found = web::painted(|ui| topic(ui, "Purchases", "HelpWithPurchase"));
        assert!(found.iter().any(|f| f.1 == ROW && f.0.size() == vec2(712.0, 64.0)));
    }
}
