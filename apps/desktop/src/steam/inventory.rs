//! The head of an inventory in the Steam interface: a child module of
//! `builtin::inventory`. The items, their details and the market keep Aurora's
//! form on the ground of the community pages.

use super::*;
use crate::steam::web_style::{self as web, Look};
use ui::steam_style as s;

/// Whose inventory it is, how much is in it, and the ways to the market and to trades.
pub(super) fn header(ui: &mut Ui, ctx: &mut Ctx, owner: SteamId, mine: bool, tabs: &[(AppId, u64, String, Option<u32>)]) {
    let persona = ctx.state.persona(owner);
    let name = if mine && !ctx.state.persona_name.is_empty() { ctx.state.persona_name.clone() } else { persona.name.clone() };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let picture = Rect::from_min_size(row.min, vec2(48.0, 48.0));
    let face = web::spot(ui, "face", picture, &name);
    s::avatar_in(ui, picture, &art::avatar_full(persona.avatar_hash.as_deref()), Some(crate::shell::status_color(ctx.theme, &persona)));

    let mut right = row.right();
    let mut button = |label: &str, look: Look| {
        let wide = web::button_width(ui, label, look);
        let rect = Rect::from_min_size(egui::pos2(right - wide, row.top() + 8.0), vec2(wide, 32.0));
        right = rect.left() - 6.0;
        web::button_at(ui, ("head", label), rect, label, look).clicked()
    };
    if button(t!("Community Market"), Look::Tint) {
        ctx.navigate(crate::steam::market::PAGE, None);
    }
    if mine {
        if button(t!("Trade offers"), Look::Buy) {
            crate::links::open_http(&format!("https://steamcommunity.com/profiles/{owner}/tradeoffers/"));
        }
    } else if ctx.state.friends.get(&owner) == Some(&Relationship::Friend) && button(t!("Offer a trade"), Look::Buy) {
        crate::links::open_http(&format!("https://steamcommunity.com/tradeoffer/new/?partner={}", owner & 0xFFFF_FFFF));
    }

    let x = picture.right() + 14.0;
    let short = web::cut(ui.painter(), &name, w::font(24.0), Color32::WHITE, right - x - 180.0).text().to_owned();
    let link = web::link_at(ui, "name", egui::pos2(x, row.top() + 17.0), &short, w::font(24.0), Color32::WHITE);
    let after = s::line(ui.painter(), egui::pos2(link.rect.right() + 8.0, row.top() + 17.0), Align::Min, "»", w::font(20.0), web::GREY).right();
    s::line(ui.painter(), egui::pos2(after + 8.0, row.top() + 17.0), Align::Min, t!("Inventory"), w::font(24.0), web::GREY);
    let total: u64 = tabs.iter().map(|(app, section, _, n)| n.map(u64::from).or_else(|| ctx.state.inventories.get(&(owner, *app, *section)).map(|i| i.total as u64)).unwrap_or(0)).sum();
    let games = tabs.iter().map(|t| t.0).collect::<HashSet<_>>().len();
    s::line(ui.painter(), egui::pos2(x, row.top() + 41.0), Align::Min, &t!("{n} items in {games} games", n = web::count(total), games = games), w::font(12.0), web::GREY);
    if face.clicked() || link.clicked() {
        ctx.navigate("profile", Some(owner.to_string()));
    }
    ui.add_space(14.0);
}

/// One of several choices as a drop list, where Aurora has a row of buttons:
/// that row does not fit beside the filters at the width of Steam's window.
pub(super) fn choose<T: PartialEq + Copy>(ui: &mut Ui, _t: &Theme, value: &mut T, options: &[(T, &str)]) -> bool {
    s::choose(ui, value, options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_is_a_drop_list_of_the_height_of_a_field() {
        let ctx = egui::Context::default();
        let theme = Theme { widget_style: ui::WidgetStyle::Steam, ..Theme::nevko() };
        ui::install_fonts(&ctx);
        theme.apply(&ctx);
        let mut height = 0.0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let top = ui.cursor().top();
            ui.spacing_mut().item_spacing.y = 0.0;
            choose(ui, &theme, &mut 1, &[(1, "Newest"), (2, "Name")]);
            height = ui.cursor().top() - top;
        });
        out.textures_delta.clear();
        assert_eq!(height, 34.0);
    }
}
