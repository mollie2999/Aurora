//! The page "Notifications" of the settings: the pop-ups of this computer, and
//! under them where Steam shows each kind of notification. Those choices belong
//! to the account: the bell, the mobile app, email and the official client
//! follow them.

use super::*;
use model::{EmailKind, EmailOptOut, FamilyRole, NotifyPrefs, SteamId};

/// The place that is no part of [`NotifyPrefs`]: Steam keeps the emails apart,
/// see [`EmailOptOut`].
const EMAIL: u32 = 4;
/// The places in the order of Steam's list.
const PLACES: [u32; 4] = [EMAIL, NotifyPrefs::TOAST, NotifyPrefs::MOBILE, NotifyPrefs::FEED];
pub(in crate::builtin::settings) const WEBSITE: &str = "https://store.steampowered.com/account/notificationsettings";

/// What this page remembers between frames.
#[derive(Default)]
pub(super) struct State {
    /// The account whose emails and family were asked for.
    asked: Option<SteamId>,
}

impl State {
    /// Another page is open: the next visit asks again.
    pub(super) fn left(&mut self) {
        self.asked = None;
    }
}

/// One line of the choices.
struct Line {
    label: &'static str,
    /// The kind of notification, as in [`model::Notification::kind`].
    kind: Option<i32>,
    /// The email about the same thing, which can be refused.
    email: Option<EmailKind>,
}

fn line(kind: i32, label: &'static str) -> Line {
    Line { label, kind: Some(kind), email: None }
}

fn email(email: EmailKind, label: &'static str) -> Line {
    Line { label, kind: None, email: Some(email) }
}

/// Steam's groups and the order in them. `role` is the one in the family.
fn groups(role: Option<FamilyRole>) -> Vec<(&'static str, Vec<Line>)> {
    let family = match role {
        Some(FamilyRole::Adult) => vec![
            line(16, t!("Someone invites me to a Steam Family")),
            line(17, t!("A child in my family asks me to buy something")),
            line(15, t!("A child in my family asks me to allow a Steam feature")),
            line(18, t!("A child in my family asks me for more playtime")),
        ],
        Some(FamilyRole::Child) => vec![
            line(19, t!("An adult in my family decides on a purchase I asked for")),
            line(20, t!("An adult in my family decides on a Steam feature I asked for")),
            line(21, t!("An adult in my family decides on the playtime I asked for")),
            line(22, t!("A game I asked for is now mine")),
        ],
        _ => vec![],
    };
    vec![
        (t!("Store News"), vec![Line { email: Some(EmailKind::SeasonalPromo), ..line(6, t!("There's a major sale")) }]),
        (
            t!("Personal Activity"),
            vec![
                line(5, t!("I receive a friend invitation")),
                line(3, t!("Someone replies in a discussion I subscribed to")),
                line(4, t!("Something new arrives in my inventory")),
                line(2, t!("I receive a gift")),
                line(9, t!("Someone sends me a trade offer")),
                line(11, t!("Steam Support has answered me")),
                line(12, t!("It's my turn in a game (Steam Turn)")),
                line(28, t!("Someone invites me to a Playtest or a Limited Launch")),
                email(EmailKind::CuratorConnect, t!("A Steam Curator group I belong to gets a game or application from its developer to review")),
                email(EmailKind::Award, t!("I receive Steam Community Awards")),
                email(EmailKind::YearInReview, t!("My Steam Replay for the year is ready")),
            ],
        ),
        (
            t!("Wishlist Activity"),
            vec![
                Line { email: Some(EmailKind::WishlistSale), ..line(8, t!("Something on my wishlist gets a discount")) },
                email(EmailKind::WishlistRelease, t!("Something on my wishlist comes out, as a full release or in Early Access, or leaves Early Access")),
                email(EmailKind::WishlistDemo, t!("There is a new demo of something on my wishlist")),
            ],
        ),
        (t!("Steam Family Activity"), family),
        (
            t!("Developer / Game News"),
            vec![
                email(EmailKind::CreatorRelease, t!("A publisher or developer I follow brings out a title, complete or in Early Access, or ends the Early Access of one")),
                email(EmailKind::CreatorDemo, t!("There is a new demo from a publisher or developer I follow")),
                email(EmailKind::LibraryEvent, t!("Game-specific event notifications")),
                email(EmailKind::SeasonPass, t!("There is new content for a season pass I own")),
                email(EmailKind::Roadmap, t!("A game I follow adds content that was planned on its roadmap")),
            ],
        ),
    ]
}

/// Steam always sends an email about these: a gift, an answer of the support,
/// an invitation to a family, the wish of a child.
fn always_by_email(kind: Option<i32>) -> bool {
    matches!(kind, Some(2 | 11 | 16 | 17))
}

/// The name of a place, in the open list or `short` in the closed field.
fn place(target: u32, short: bool) -> &'static str {
    match (target, short) {
        (EMAIL, _) => t!("Email|notify"),
        (NotifyPrefs::TOAST, true) => t!("Toast|notify"),
        (NotifyPrefs::TOAST, false) => t!("Client Toast|notify"),
        (NotifyPrefs::MOBILE, true) => t!("Mobile|notify"),
        (NotifyPrefs::MOBILE, false) => t!("Mobile App|notify"),
        _ => t!("Feed|notify"),
    }
}

impl Line {
    /// The places this line offers, with what is chosen and why some are fixed.
    /// Empty when Steam has not named it for this account.
    fn places(&self, prefs: &NotifyPrefs, emails: Option<&EmailOptOut>) -> Vec<(u32, s::Tick<'static>)> {
        let targets = self.kind.and_then(|kind| prefs.targets(kind));
        let always = always_by_email(self.kind) && targets.is_some();
        let refusable = emails.zip(self.email);
        let offered = |target| if target == EMAIL { always || refusable.is_some() } else { targets.is_some() };
        let tick = |target| {
            let (on, locked) = match target {
                EMAIL if always => (true, Some(t!("Steam always sends this kind of email"))),
                EMAIL => {
                    let (all, refused) = refusable.map(|(out, kind)| (out.all, out.kinds.contains(&kind))).unwrap_or_default();
                    (!all && !refused, all.then(|| t!("You have opted out of all emails, so this one is off too")))
                }
                _ => {
                    let targets = targets.unwrap_or_default();
                    let follows = target == NotifyPrefs::FEED && targets & (NotifyPrefs::TOAST | NotifyPrefs::MOBILE) != 0;
                    (targets & target != 0, follows.then(|| t!("Feed stays on as long as Toast or Mobile is on")))
                }
            };
            s::Tick { label: place(target, false), on, locked }
        };
        PLACES.into_iter().filter(|target| offered(*target)).map(|target| (target, tick(target))).collect()
    }

    /// The command that turns a place on or off.
    fn toggle(&self, target: u32, prefs: &NotifyPrefs, emails: Option<&EmailOptOut>) -> Option<Command> {
        if target == EMAIL {
            let (mut out, kind) = (emails?.clone(), self.email?);
            if !out.kinds.remove(&kind) {
                out.kinds.insert(kind);
            }
            return Some(Command::SetEmailOptOut(out));
        }
        let mut prefs = prefs.clone();
        prefs.toggle(self.kind?, target).then_some(Command::SetNotifyPrefs(prefs))
    }
}

pub(super) fn show(ui: &mut Ui, ctx: &mut Ctx, flags: &SharedFlags, page: &mut State) {
    on_this_computer(ui, flags);
    let online = ctx.state.link == client::Link::Online;
    if online && page.asked != Some(ctx.state.steam_id) {
        page.asked = Some(ctx.state.steam_id);
        ctx.send(Command::LoadEmailOptOut);
        if ctx.state.family.is_none() {
            ctx.send(Command::LoadFamily { language: i18n::language().steam_name().into() });
        }
    }
    let Some(prefs) = ctx.state.notify_prefs.as_ref().filter(|_| online) else {
        s::group_title(ui, t!("Steam's notifications"));
        let help = t!("Steam has not sent your choices. You find them here once Aurora is connected, and on Steam's website.");
        if button(ui, t!("Steam's notifications"), help, t!("Open website|steam")) {
            web(WEBSITE);
        }
        return;
    };
    let emails = ctx.state.email_opt_out.as_ref().and_then(|r| r.as_ref().ok());
    let family = ctx.state.family.as_ref().and_then(|r| r.as_ref().ok()).filter(|f| f.family.is_some());
    let mut change = None;
    for (title, lines) in groups(family.map(|f| f.role)) {
        let lines: Vec<_> = lines.into_iter().map(|line| (line.places(prefs, emails), line)).filter(|l| !l.0.is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        s::group_title(ui, title);
        for (places, line) in lines {
            let chosen: Vec<_> = places.iter().filter(|p| p.1.on).map(|p| place(p.0, true)).collect();
            let ticks: Vec<_> = places.iter().map(|p| p.1).collect();
            let clicked = s::setting(ui, line.label, "", |ui| {
                ui.push_id(line.label, |ui| s::choose_many(ui, &chosen.join(", "), t!("Notify me via"), 260.0, &ticks)).inner
            });
            if let Some(i) = clicked {
                change = line.toggle(places[i].0, prefs, emails);
            }
        }
    }
    if let Some(out) = emails {
        s::group_title(ui, t!("Email Opt-out"));
        let mut out = out.clone();
        let help = t!("Purchase receipts, Steam Guard access codes and other messages about your account still arrive.");
        if s::setting_switch(ui, t!("Refuse all marketing emails"), help, &mut out.all) {
            change = Some(Command::SetEmailOptOut(out));
        }
    }
    if let Some(command) = change {
        ctx.send(command);
    }
}

/// The pop-ups of Aurora and of the desktop.
fn on_this_computer(ui: &mut Ui, flags: &SharedFlags) {
    // Only on Linux does the desktop show them.
    let place = if cfg!(target_os = "linux") { t!("Aurora shows it in its window, and your desktop does while the window is hidden.") } else { "" };
    edit(flags, |f| {
        s::group_title(ui, t!("Client Notifications"));
        s::setting_switch(ui, t!("Steam notifications"), t!("Show a pop-up for gifts, items, friend requests, sales and more."), &mut f.toast_notifications);
        s::setting_switch(ui, t!("When a download finishes"), place, &mut f.notify_download);
        s::group_title(ui, t!("Friend Notifications"));
        s::setting_switch(ui, t!("When a friend starts playing"), place, &mut f.notify_friend_game);
        s::setting_switch(ui, t!("When a friend comes online"), place, &mut f.notify_friend_online);
        s::setting_switch(ui, t!("When somebody writes to me directly"), t!("Messages of group chats follow this switch too."), &mut f.toast_messages);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(role: Option<FamilyRole>, kind: i32) -> Line {
        groups(role).into_iter().flat_map(|g| g.1).find(|line| line.kind == Some(kind)).unwrap()
    }

    #[test]
    fn a_line_offers_the_places_steam_has_for_it() {
        let prefs = NotifyPrefs(vec![(2, 9), (3, 1), (6, 0), (8, 3)]);
        let emails = EmailOptOut { all: false, kinds: [EmailKind::WishlistSale].into() };
        let places = |line: &Line, emails| line.places(&prefs, emails).iter().map(|(target, tick)| (*target, tick.on, tick.locked.is_some())).collect::<Vec<_>>();
        // A gift: the email always comes, and the feed follows the pop-up.
        assert_eq!(places(&find(None, 2), Some(&emails)), [(4, true, true), (8, true, false), (2, false, false), (1, true, true)]);
        assert_eq!(places(&find(None, 3), Some(&emails)), [(8, false, false), (2, false, false), (1, true, false)], "no email about it");
        assert_eq!(places(&find(None, 8), Some(&emails)), [(4, false, false), (8, false, false), (2, true, false), (1, true, true)]);
        assert_eq!(places(&find(None, 8), None).len(), 3, "the emails have not come yet");
        // All refused: each says so.
        let none = EmailOptOut { all: true, ..Default::default() };
        assert_eq!(places(&find(None, 6), Some(&none))[0], (4, false, true));
        // Steam did not name it for this account.
        assert!(places(&find(None, 9), Some(&emails)).is_empty());
    }

    #[test]
    fn a_click_sends_the_whole_list_or_the_emails() {
        let prefs = NotifyPrefs(vec![(2, 0), (8, 3), (99, 7)]);
        let emails = EmailOptOut { all: false, kinds: [EmailKind::Award].into() };
        let gift = find(None, 2).toggle(NotifyPrefs::TOAST, &prefs, Some(&emails));
        assert!(matches!(gift, Some(Command::SetNotifyPrefs(p)) if p == NotifyPrefs(vec![(2, 9), (8, 3), (99, 7)])));
        let sale = find(None, 8);
        let refused = sale.toggle(EMAIL, &prefs, Some(&emails));
        assert!(matches!(&refused, Some(Command::SetEmailOptOut(out)) if out.kinds == [EmailKind::WishlistSale, EmailKind::Award].into()), "{refused:?}");
        assert!(sale.toggle(EMAIL, &prefs, None).is_none());
        assert!(find(None, 9).toggle(NotifyPrefs::FEED, &prefs, None).is_none(), "nothing is made up");
    }

    #[test]
    fn the_family_has_the_lines_of_the_role() {
        let kinds = |role| groups(role)[3].1.iter().filter_map(|l| l.kind).collect::<Vec<_>>();
        assert_eq!((kinds(Some(FamilyRole::Adult)), kinds(Some(FamilyRole::Child)), kinds(None)), (vec![16, 17, 15, 18], vec![19, 20, 21, 22], vec![]));
    }
}
