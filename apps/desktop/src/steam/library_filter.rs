//! What the library column looks for: the text of the search field, and the
//! choices of the panel that the filter button opens.

use super::side::Row;
use super::*;
use crate::steam::glyphs;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};
use ui::steam_style::{self as s, hex};

/// The panel, and the tongue that joins it to its button.
const PANEL: Color32 = hex(0x3f4047);
/// Drop lists and buttons on it.
const RAISED: Color32 = hex(0x52535b);
const TITLE: Color32 = hex(0x26b7ff);
const TEXT: Color32 = hex(0xc7c8ca);
/// A filter that is on.
pub(super) const ON: Color32 = hex(0x1e90ff);
/// From one line of choices to the next.
const LINE: f32 = 21.0;
/// How long after a request that was not answered, or failed, the next one goes out.
const AGAIN: Duration = Duration::from_secs(3600);
/// The id of account 0: in a filter Steam keeps only the account of a friend.
const FIRST_ACCOUNT: SteamId = 76_561_197_960_265_728;

/// One filter. A game is listed when it meets all that are on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Choice {
    SinglePlayer,
    Multiplayer,
    Cooperative,
    LocalMultiplayer,
    PrefersPad,
    FullPad,
    Vr,
    NotVr,
    Xbox,
    DualShock,
    DualSense,
    SteamInput,
    /// At least this good on the Steam Deck: 3 verified, 2 playable, 0 not tested.
    Deck(u8),
    Cards,
    Workshop,
    Achievements,
    PlayTogether,
    FamilySharing,
    Ready,
    Installed,
    Played,
    Unplayed,
    Private,
    /// A store tag. The genres are tags too.
    Tag(u32),
    /// In the library of this friend.
    Friend(SteamId),
    /// In this language, by its place in [`languages`].
    Language(usize),
    /// An accessibility feature, by its store category.
    Eased(u32),
    /// Only in the filter of a dynamic collection, without a line in the panel:
    /// its group and its number there.
    Other(usize, u32),
}

use Choice::*;

const PLAYERS: [Choice; 4] = [SinglePlayer, Multiplayer, Cooperative, LocalMultiplayer];
const STATES: [Choice; 5] = [Ready, Installed, Played, Unplayed, Private];
const HARDWARE: [Choice; 4] = [PrefersPad, FullPad, Vr, NotVr];
const FEATURES: [Choice; 5] = [Cards, Workshop, Achievements, PlayTogether, FamilySharing];
const GENRES: [Choice; 10] = [Tag(19), Tag(21), Tag(597), Tag(492), Tag(128), Tag(699), Tag(122), Tag(599), Tag(701), Tag(9)];
const PADS: [Choice; 4] = [Xbox, DualShock, DualSense, SteamInput];
const DECK: [Choice; 3] = [Deck(3), Deck(2), Deck(0)];
const GAMEPLAY: [Choice; 2] = [Eased(78), Eased(79)];
const VISUAL: [Choice; 6] = [Eased(64), Eased(65), Eased(66), Eased(82), Eased(67), Eased(81)];
const AUDIO: [Choice; 4] = [Eased(68), Eased(69), Eased(70), Eased(71)];
const INPUT: [Choice; 7] = [Eased(75), Eased(76), Eased(77), Eased(74), Eased(80), Eased(72), Eased(73)];

/// Steam's languages in its order: the name in the app info, the one to show.
pub(crate) fn languages() -> [(&'static str, &'static str); 31] {
    [
        ("english", t!("English")),
        ("german", t!("German")),
        ("french", t!("French")),
        ("italian", t!("Italian")),
        ("koreana", t!("Korean")),
        ("spanish", t!("Spanish - Spain")),
        ("schinese", t!("Chinese - Simplified")),
        ("tchinese", t!("Chinese - Traditional")),
        ("russian", t!("Russian")),
        ("thai", t!("Thai")),
        ("japanese", t!("Japanese")),
        ("portuguese", t!("Portuguese - Portugal")),
        ("polish", t!("Polish")),
        ("danish", t!("Danish")),
        ("dutch", t!("Dutch")),
        ("finnish", t!("Finnish")),
        ("norwegian", t!("Norwegian")),
        ("swedish", t!("Swedish")),
        ("hungarian", t!("Hungarian")),
        ("czech", t!("Czech")),
        ("romanian", t!("Romanian")),
        ("turkish", t!("Turkish")),
        ("brazilian", t!("Portuguese - Brazil")),
        ("bulgarian", t!("Bulgarian")),
        ("greek", t!("Greek")),
        ("arabic", t!("Arabic")),
        ("ukrainian", t!("Ukrainian")),
        ("latam", t!("Spanish - Latin America")),
        ("vietnamese", t!("Vietnamese")),
        ("indonesian", t!("Indonesian")),
        ("malay", t!("Malay")),
    ]
}

impl Choice {
    /// Its words where Aurora has them by itself: tags and friends have names of their own.
    fn label(self) -> &'static str {
        match self {
            SinglePlayer => t!("Single player"),
            Multiplayer => t!("Multiplayer|steam"),
            Cooperative => t!("Cooperative"),
            LocalMultiplayer => t!("Local Multiplayer"),
            PrefersPad => t!("Controller Preferred"),
            FullPad => t!("Full Controller Support"),
            Vr => "VR",
            NotVr => t!("Non-VR Games"),
            Xbox => t!("Xbox Controller"),
            DualShock => t!("DualShock Controller"),
            DualSense => t!("DualSense Controller"),
            SteamInput => t!("Steam Input API"),
            Deck(3) => t!("Verified On Deck"),
            Deck(2) => t!("Verified and Playable on Deck"),
            Deck(_) => t!("Verified, Playable, and Untested on Deck"),
            Cards => t!("Trading cards"),
            Workshop => t!("Workshop|steam"),
            Achievements => t!("Achievements"),
            PlayTogether => t!("Remote Play Together"),
            FamilySharing => t!("Family Sharing"),
            Ready => t!("Ready to play|steam"),
            Installed => t!("Installed locally"),
            Played => t!("Played|steam"),
            Unplayed => t!("Unplayed"),
            Private => t!("Private|steam"),
            Tag(19) => t!("Action|steam"),
            Tag(21) => t!("Adventure|steam"),
            Tag(597) => t!("Casual|steam"),
            Tag(492) => t!("Indie|steam"),
            Tag(128) => t!("Massively Multiplayer|steam"),
            Tag(699) => t!("Racing|steam"),
            Tag(122) => t!("RPG|steam"),
            Tag(599) => t!("Simulation|steam"),
            Tag(701) => t!("Sports|steam"),
            Tag(9) => t!("Strategy|steam"),
            Language(i) => languages()[i].1,
            Eased(64) => t!("Adjustable Text Size"),
            Eased(65) => t!("Subtitle Options"),
            Eased(66) => t!("Color Alternatives"),
            Eased(67) => t!("Camera Comfort"),
            Eased(68) => t!("Custom Volume Controls"),
            Eased(69) => t!("Stereo Sound"),
            Eased(70) => t!("Surround Sound"),
            Eased(71) => t!("Narrated Game Menus"),
            Eased(72) => t!("Chat Speech-to-text"),
            Eased(73) => t!("Chat Text-to-speech"),
            Eased(74) => t!("Playable without Quick Time Events"),
            Eased(75) => t!("Keyboard Only Option"),
            Eased(76) => t!("Mouse Only Option"),
            Eased(77) => t!("Touch Only Option"),
            Eased(78) => t!("Adjustable Difficulty"),
            Eased(79) => t!("Save Anytime"),
            Eased(80) => t!("Playable at Your Own Pace"),
            Eased(81) => t!("Playable without Vision"),
            Eased(82) => t!("Contrast Controls"),
            Other(1, 5) => t!("Runs on Linux"),
            Other(2, 17) => t!("DualShock Controller"),
            Other(2, 19) => t!("DualSense Controller"),
            Other(2, 10) => "Steam Cloud",
            Other(2, 22) => "HDR",
            Other(2, 24) => t!("Compatible|steam"),
            Other(2, 25) => t!("Compatible and Untested"),
            Tag(_) | Friend(_) => "",
            Eased(_) | Other(..) => t!("Unknown|filter"),
        }
    }

    /// What Steam says about it under the pointer. Tags and friends have a text with their name.
    fn help(self) -> &'static str {
        match self {
            SinglePlayer => t!("Games you can play on your own."),
            Multiplayer => t!("Games several people can play."),
            Cooperative => t!("Games where players work together."),
            LocalMultiplayer => t!("Games with local multiplayer"),
            PrefersPad => t!("Games whose developer advises using a controller"),
            FullPad => t!("Games you can play from start to finish with only a controller."),
            Vr => t!("Games you can play in virtual reality."),
            NotVr => t!("Games without VR."),
            Xbox => t!("Games you can play with an Xbox controller. Some may still need a mouse and keyboard, for example in a launcher or to type text."),
            DualShock | Other(2, 17) => t!("Games you can play with a Sony DualShock wireless controller. Some may still need a mouse and keyboard, for example in a launcher or to type text."),
            DualSense | Other(2, 19) => t!("Games you can play with a Sony DualSense wireless controller. Some may still need a mouse and keyboard, for example in a launcher or to type text."),
            SteamInput => t!("Games built fully on the Steam Input API. They work well with more than 300 different devices."),
            Deck(3) => t!("Games that passed every test for Steam Deck Verified."),
            Deck(2) => t!("Games verified for Steam Deck, and playable ones that may take some extra work to set up or to control."),
            Deck(_) => t!("Games rated Verified or Playable for Steam Deck, and those not tested on it yet."),
            Cards => t!("Games where you earn Steam trading cards."),
            Workshop => t!("Games that use the Steam Workshop."),
            Achievements => t!("Games with Steam achievements to unlock."),
            PlayTogether => t!("Games you can play through Remote Play Together."),
            FamilySharing => t!("Games that can be shared with a Steam Family"),
            // Steam's text for the first one also names streaming, which Aurora does not have.
            Ready | Installed => t!("Games already installed on this computer."),
            Played => t!("Games you have started at least once."),
            Unplayed => t!("Games you have never started."),
            Private => t!("Marked as Private"),
            Other(2, 10) => t!("Games that keep their saves in Steam Cloud."),
            Other(2, 22) => t!("Games that can show an HDR picture."),
            Other(2, 24) => t!("Games that passed the SteamOS compatibility tests"),
            Other(2, 25) => t!("Games that passed the SteamOS compatibility tests, and games without a test result yet"),
            Other(1, 5) => t!("Hide games that don't run on Linux"),
            Other(..) => t!("Aurora can't tell which games meet this filter, so it finds none."),
            Tag(_) | Friend(_) | Language(_) | Eased(_) => "",
        }
    }

    /// The group and the number under which Steam keeps it in the filter of a
    /// dynamic collection.
    fn stored(self) -> (usize, u32) {
        match self {
            Installed => (1, 1),
            Ready => (1, 2),
            Played => (1, 3),
            Unplayed => (1, 4),
            Private => (1, 6),
            FullPad => (2, 1),
            Xbox => (2, 2),
            Vr => (2, 3),
            Cards => (2, 4),
            Workshop => (2, 5),
            Achievements => (2, 6),
            SinglePlayer => (2, 7),
            Multiplayer => (2, 8),
            Cooperative => (2, 9),
            PlayTogether => (2, 11),
            Deck(3) => (2, 12),
            Deck(2) => (2, 13),
            Deck(_) => (2, 14),
            DualShock => (2, 16),
            DualSense => (2, 18),
            SteamInput => (2, 20),
            PrefersPad => (2, 21),
            FamilySharing => (2, 23),
            NotVr => (2, 26),
            LocalMultiplayer => (2, 27),
            Tag(tag) => (4, tag),
            Friend(id) => (6, model::account_id(id)),
            // 29 is the Chinese of the client for China.
            Language(i) => (7, i as u32 + u32::from(i >= 29)),
            Eased(category) => (8, category),
            Other(group, number) => (group, number),
        }
    }

    fn read(group: usize, number: u32) -> Self {
        let mut panel = [&PLAYERS[..], &STATES, &HARDWARE, &FEATURES, &PADS, &DECK].into_iter().flatten();
        match (group, number) {
            (4, tag) => Tag(tag),
            (6, account) => Friend(FIRST_ACCOUNT + SteamId::from(account)),
            (7, 0..=28) => Language(number as usize),
            (7, 30 | 31) => Language(number as usize - 1),
            (8, category) => Eased(category),
            _ => panel.find(|c| c.stored() == (group, number)).copied().unwrap_or(Other(group, number)),
        }
    }

    /// The store categories of which the game must have one.
    fn categories(self) -> &'static [u32] {
        match self {
            SinglePlayer => &[2],
            Multiplayer => &[1, 20, 24, 27, 36, 37],
            Cooperative => &[9, 38, 39],
            LocalMultiplayer => &[24, 37, 39],
            PrefersPad => &[60],
            FullPad => &[28],
            Vr => &[31, 53, 54],
            Xbox => &[18, 28],
            DualShock => &[55, 56],
            DualSense => &[57, 58],
            SteamInput => &[59],
            Cards => &[29],
            Workshop => &[30],
            Achievements => &[22],
            PlayTogether => &[44],
            FamilySharing => &[62],
            Other(2, 10) => &[23],
            Other(2, 17) => &[56],
            Other(2, 19) => &[58],
            Other(2, 22) => &[61],
            _ => &[],
        }
    }

    /// Whether Aurora can tell which games meet it.
    fn followed(self) -> bool {
        !matches!(self, Other(..)) || !self.categories().is_empty() || matches!(self, Other(1, 5) | Other(2, 24 | 25))
    }

    /// Whether Steam has told what this filter goes by. A failure is no answer,
    /// but in the library of a friend that is private nothing is found.
    fn answered(self, state: &client::State) -> bool {
        match self {
            Played | Unplayed => matches!(state.player_games.get(&state.steam_id), Some(Ok(_))),
            Friend(id) => state.friend_apps.get(&id).is_some_and(|apps| apps.as_ref().err().is_none_or(|e| e == "private")),
            Private => state.private_apps.is_some(),
            _ => true,
        }
    }

    /// Its place among the filters over the list: Steam sorts them by kind.
    fn rank(self) -> u8 {
        match self {
            Ready | Installed | Played | Unplayed | Private => 1,
            Tag(_) => 2,
            Friend(_) => 3,
            Language(_) => 4,
            Eased(_) => 5,
            _ => 0,
        }
    }

    /// Only one of these can be on.
    fn excludes(self, other: Choice) -> bool {
        let both = |a: Choice, b: Choice| (self, other) == (a, b) || (other, self) == (a, b);
        let same = |set: &[Choice]| set.contains(&self) && set.contains(&other);
        // The ratings for SteamOS, the Steam Machine and the Steam Frame share the list of the Steam Deck.
        let rating = |c: Choice| matches!(c, Deck(_) | Other(2, 24 | 25 | 29..=34));
        both(Vr, NotVr) || both(Played, Unplayed) || same(&PADS) || rating(self) && rating(other) || matches!((self, other), (Language(_), Language(_)))
    }
}

/// Turns `choice` on or off.
fn set(choices: &mut Vec<Choice>, choice: Choice, on: bool) {
    choices.retain(|c| *c != choice && !(on && c.excludes(choice)));
    if on {
        choices.push(choice);
        choices.sort_by_key(|c| c.rank());
    }
}

/// What a list goes by: a text, and groups of filters. A game has to meet all
/// filters of a group or, where the flag is set, one of them.
#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Rules {
    text: String,
    groups: Vec<(bool, Vec<Choice>)>,
    /// Types or genres of old: a collection of Steam does not go by them, but
    /// with them its filter is not empty.
    idle: bool,
}

impl Rules {
    pub(super) fn all(text: &str, choices: &[Choice]) -> Self {
        Self { text: text.trim().to_lowercase(), groups: vec![(false, choices.to_vec())], idle: false }
    }

    /// The filter of a dynamic collection. `None` if it is of another version
    /// than the one Steam has now; Steam does not use such a filter either.
    pub(super) fn read(filter: &Value) -> Option<Self> {
        if filter["nFormatVersion"] != 2 {
            return None;
        }
        let mut rules = Self::all(filter["strSearchText"].as_str().unwrap_or_default(), &[]);
        for (i, group) in filter["filterGroups"].as_array().into_iter().flatten().enumerate() {
            // What is no number is an option that this version does not know.
            let numbers = group["rgOptions"].as_array().into_iter().flatten().map(|n| n.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0));
            // Steam takes "all games", the last line of the list for the Steam Deck, out of the filter.
            let choices: Vec<Choice> = numbers.filter(|n| (i, *n) != (2, 15)).map(|n| Choice::read(i, n)).collect();
            if matches!(i, 0 | 3) {
                rules.idle |= !choices.is_empty();
            } else {
                rules.groups.push((group["bAcceptUnion"] == true, choices));
            }
        }
        Some(rules)
    }

    fn choices(&self) -> impl Iterator<Item = Choice> {
        self.groups.iter().flat_map(|g| &g.1).copied()
    }

    /// In the order of the chips.
    pub(super) fn sorted(&self) -> Vec<Choice> {
        let mut choices: Vec<Choice> = self.choices().collect();
        choices.sort_by_key(|c| c.rank());
        choices
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    /// Why a collection with the filter `spec` may hold more in Steam than here, if so.
    pub(super) fn gap(spec: &Value, state: &client::State) -> Option<&'static str> {
        let Some(rules) = Self::read(spec) else {
            return Some(t!("This filter is of a newer version of Steam. Aurora keeps it as it is and shows only the games you added."));
        };
        if !rules.choices().all(Choice::followed) {
            return Some(t!("Aurora can't tell which games meet this filter, so it finds none."));
        }
        let answered = state.apps.is_some() && rules.choices().all(|c| c.answered(state));
        (!answered).then(|| t!("Steam hasn't sent everything this filter needs yet."))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty() && self.choices().next().is_none() && !self.idle
    }
}

fn blank_group(i: usize) -> Value {
    json!({ "rgOptions": [], "bAcceptUnion": i == 0 })
}

/// The filter of a new dynamic collection, as Steam writes it.
pub(super) fn blank() -> Value {
    let groups: Vec<Value> = (0..9).map(blank_group).collect();
    json!({ "nFormatVersion": 2, "strSearchText": "", "filterGroups": groups, "setSuggestions": {} })
}

/// Puts into a filter of Steam what is in `after` and not in `before`, and takes
/// out what is only in `before`. All else in it stays. True if it changed.
pub(super) fn store(filter: &mut Value, before: &[Choice], after: &[Choice]) -> bool {
    let changes = before.iter().filter(|c| !after.contains(c)).map(|c| (c, false)).chain(after.iter().filter(|c| !before.contains(c)).map(|c| (c, true)));
    let mut changed = false;
    for (choice, on) in changes {
        let (group, number) = choice.stored();
        let Some(groups) = filter.get_mut("filterGroups").and_then(Value::as_array_mut) else { continue };
        // Languages and accessibility came later: an old filter ends before them.
        while groups.len() <= group {
            groups.push(blank_group(groups.len()));
        }
        let Some(whole) = groups[group].as_object_mut() else { continue };
        let Some(options) = whole.entry("rgOptions").or_insert_with(|| json!([])).as_array_mut() else { continue };
        options.retain(|n| *n != number);
        if on {
            options.push(number.into());
        }
        changed = true;
    }
    changed
}

/// [`Rules`], prepared for one frame.
pub(super) struct Sieve<'a> {
    rules: &'a Rules,
    played: HashSet<AppId>,
    private: Option<&'a HashSet<AppId>>,
    /// What is in the library of each friend, and what of it that friend lends to the player.
    friends: HashMap<SteamId, (&'a HashSet<AppId>, HashSet<AppId>)>,
}

/// The games of the family that `friend` lends to the player. Where several own
/// a game and the player prefers none of them, it is not known whose copy Steam
/// gives: such a game is left out here.
fn lent(state: &client::State, friend: SteamId) -> HashSet<AppId> {
    let Some(family) = super::home::family(state) else { return HashSet::new() };
    let borrowed = family.shared.iter().filter(|a| !a.owners.contains(&state.steam_id));
    let lends = |a: &&model::SharedApp| match family.preferred.iter().find(|p| p.0 == a.app_id) {
        Some((_, lender)) => *lender == friend,
        None => a.owners == [friend],
    };
    borrowed.filter(lends).map(|a| a.app_id).collect()
}

impl<'a> Sieve<'a> {
    pub(super) fn new(rules: &'a Rules, state: &'a client::State, local: &local::LocalState) -> Self {
        let mut played = HashSet::new();
        if rules.choices().any(|c| matches!(c, Played | Unplayed)) {
            let mine = state.player_games.get(&state.steam_id).and_then(|g| g.as_ref().ok()).into_iter().flatten();
            played.extend(mine.filter(|g| g.last_played.is_some() || g.playtime_minutes > 0).map(|g| g.app_id));
            played.extend(local.games.iter().filter(|g| g.last_played.is_some() || g.playtime_minutes.is_some_and(|m| m > 0)).map(|g| g.app_id));
        }
        let friends = rules.choices().filter_map(|c| {
            let Friend(id) = c else { return None };
            Some((id, (state.friend_apps.get(&id)?.as_ref().ok()?, lent(state, id))))
        });
        Self { rules, played, private: state.private_apps.as_ref(), friends: friends.collect() }
    }

    pub(super) fn passes(&self, row: &Row) -> bool {
        let text = &self.rules.text;
        let meets = |(one, choices): &(bool, Vec<Choice>)| match one {
            true => choices.is_empty() || choices.iter().any(|c| self.meets(row, *c)),
            false => choices.iter().all(|c| self.meets(row, *c)),
        };
        (model::contains_ignore_case(&row.name, text) || row.id.to_string() == *text) && self.rules.groups.iter().all(meets)
    }

    fn meets(&self, row: &Row, choice: Choice) -> bool {
        let app = row.owned;
        let has = |ids: &[u32]| app.is_some_and(|a| ids.iter().any(|c| a.categories.contains(c)));
        match choice {
            Ready | Installed => row.here(),
            Played => self.played.contains(&row.id),
            Unplayed => !self.played.contains(&row.id),
            Private => self.private.is_some_and(|p| p.contains(&row.id)),
            NotVr => !has(&[54]),
            // Also what has no rating, such as a game that was added by hand.
            Deck(0) => app.is_none_or(|a| a.deck != 1),
            Deck(least) => app.is_some_and(|a| a.deck >= least),
            Tag(tag) => app.is_some_and(|a| a.tags.contains(&tag)),
            Friend(id) => self.friends.get(&id).is_some_and(|(apps, lent)| apps.contains(&row.id) && !lent.contains(&row.id)),
            Language(i) => app.is_some_and(|a| a.languages.iter().any(|l| l == languages()[i].0)),
            Eased(category) => has(&[category]),
            // "Runs on this computer".
            Other(1, 5) => !cfg!(target_os = "linux") || row.runs_on_linux(),
            Other(2, 24) => app.is_some_and(|a| a.steam_os >= 2),
            Other(2, 25) => app.is_none_or(|a| a.steam_os != 1),
            // Nothing meets a filter that is not known, as in Steam.
            _ => has(choice.categories()),
        }
    }
}

/// Chips beside and under each other, from the left end of `room`.
pub(super) struct Chips {
    room: Rect,
    at: egui::Pos2,
}

#[derive(Default)]
pub(super) struct ChipLook {
    pub fill: Color32,
    /// The picture before the name: the first one of these that loads.
    pub faces: Vec<String>,
    /// The picture is that of a game, else of a friend.
    pub of_game: bool,
    /// A game that was taken out: red and crossed out.
    pub removed: bool,
    pub cross: bool,
}

impl Chips {
    /// `room` is one line high.
    pub(super) fn new(room: Rect) -> Self {
        Self { room, at: room.min + vec2(4.0, 4.0) }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.at == self.room.min + vec2(4.0, 4.0)
    }

    pub(super) fn height(&self) -> f32 {
        (self.at.y + 26.0 - self.room.top()).max(self.room.height())
    }

    /// One more chip. Returns it, and whether its cross was clicked.
    pub(super) fn add(&mut self, ui: &mut Ui, id: impl egui::AsIdSalt, name: &str, look: &ChipLook) -> (egui::Response, bool) {
        let color = if look.removed { hex(0x8f3636) } else { Color32::WHITE };
        // Where the picture begins, and the name.
        let (picture, words) = match (look.faces.is_empty(), look.of_game) {
            (true, _) => (0.0, 6.0),
            (_, true) => (2.0, 24.0),
            (_, false) => (6.0, 30.0),
        };
        let end = if look.cross { 20.0 } else { 6.0 };
        // Steam cuts only the names of friends. Others end with the line at the latest.
        let friend = !look.faces.is_empty() && !look.of_game;
        let text = match friend {
            true => ui.painter().layout_no_wrap(name.to_owned(), w::font(13.0), color),
            false => s::cut(ui.painter(), name, w::font(13.0), color, self.room.width() - 6.0 - words - end),
        };
        let shown = text.size().x.min(if friend { 120.0 } else { f32::INFINITY }).ceil();
        let size = vec2(words + shown + end, 22.0);
        if self.at.x + size.x + 2.0 > self.room.right() && self.at.x > self.room.left() + 4.0 {
            self.at = pos2(self.room.left() + 4.0, self.at.y + 26.0);
        }
        let rect = Rect::from_min_size(self.at, size);
        self.at.x += size.x + 4.0;
        let id = ui.scope_id().with(id);
        let body = ui.interact(rect, id, Sense::hover());
        body.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
        ui.painter().rect_filled(rect, CornerRadius::same(3), look.fill);
        if !look.faces.is_empty() {
            let picture = Rect::from_min_size(rect.min + vec2(picture, 2.0), egui::Vec2::splat(18.0));
            let faces: Vec<&str> = look.faces.iter().map(String::as_str).collect();
            w::paint_cover_first(ui, picture, &faces, CornerRadius::same(if look.of_game { 3 } else { 2 }));
            if look.removed {
                ui.painter().rect_filled(picture, 3, Color32::from_rgba_unmultiplied(0x83, 0, 0, 0x80));
            }
        }
        let words = Rect::from_min_size(rect.min + vec2(words, 0.0), vec2(shown, rect.height()));
        s::galley(&ui.painter().with_clip_rect(words.intersect(ui.clip_rect())), words.left_center(), Align::Min, text, color);
        if look.removed {
            ui.painter().hline(words.x_range(), words.center().y + 1.0, Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xc5, 0x4b, 0x4b, 0xb3)));
        }
        if !look.cross {
            return (body, false);
        }
        let center = pos2(rect.right() - 11.0, rect.center().y);
        let off = ui.interact(Rect::from_center_size(center, vec2(16.0, 16.0)), id.with("off"), Sense::click());
        off.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {name}", t!("Remove|steam"))));
        let color = Color32::from_white_alpha(if off.hovered() || off.has_focus() { 255 } else { 77 });
        for d in [vec2(4.0, 4.0), vec2(4.0, -4.0)] {
            ui.painter().line_segment([center - d, center + d], Stroke::new(1.5, color));
        }
        let off = off.on_hover_cursor(egui::CursorIcon::PointingHand);
        // The help shows over the cross as well.
        (body.union(off.clone()), off.clicked())
    }
}

type TagNames = Arc<Mutex<Option<HashMap<u32, String>>>>;

/// What these views remember between frames.
#[derive(Default)]
pub(super) struct State {
    pub(super) choices: Vec<Choice>,
    /// The panel is open.
    pub(super) open: bool,
    /// Its part about accessibility is.
    eased: bool,
    /// What is written in the fields for tags and friends.
    tag: String,
    friend: String,
    /// Steam's names of the store tags, and when they were asked for.
    names: Option<(Instant, TagNames)>,
    /// The installed games and those added by hand that the dynamic collections
    /// were last filled from, as one number. `None`: they are to be filled again.
    pub(super) filled: Option<u64>,
    /// When a dynamic collection has asked for the games of a player since the
    /// sign-in: the player's own, or a friend's. `None`: they have come.
    asked: HashMap<SteamId, Option<Instant>>,
}

impl State {
    /// The library itself asks for the player's own games then.
    pub(super) fn signed_in(&mut self, me: SteamId) {
        self.asked = [(me, Some(Instant::now()))].into();
        self.filled = None;
    }
}

/// A line of text to write in, without a frame, in the middle of `rect`.
pub(super) fn field(ui: &mut Ui, rect: Rect, id: egui::Id, value: &mut String, hint: (&str, Color32), size: f32) -> egui::Response {
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    // egui gives the hint this color, whatever its own is.
    ui.visuals_mut().weak_text_color = Some(hint.1);
    let hint = egui::RichText::new(hint.0).font(w::font(size)).italics();
    // Steam centers a line on its capitals, egui on all of it.
    let rect = rect.translate(vec2(0.0, if size < 13.0 { -3.0 } else { -1.0 }));
    let edit = egui::TextEdit::singleline(value)
        .id(id)
        .hint_text(hint)
        .font(w::font(size))
        .text_color(hex(0xdfe3e6))
        .frame(egui::Frame::NONE)
        .margin(Margin::ZERO)
        .align(Align2::LEFT_CENTER)
        .desired_width(rect.width());
    ui.put(rect, edit).with_edit_menu()
}

/// The cross that empties a field: 12 points in a square of 16.
pub(super) fn cross(ui: &Ui, center: egui::Pos2, id: egui::Id, name: &str, color: Color32) -> egui::Response {
    let resp = ui.interact(Rect::from_center_size(center, vec2(16.0, 16.0)), id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let color = if resp.hovered() { Color32::WHITE } else { color };
    for d in [vec2(5.5, 5.5), vec2(5.5, -5.5)] {
        ui.painter().line_segment([center - d, center + d], Stroke::new(1.1, color));
    }
    s::focus(ui, &resp, resp.rect, 2);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The capitals over a group of the panel.
fn group_title(ui: &Ui, at: egui::Pos2, title: &str) -> f32 {
    s::line(ui.painter(), at + vec2(0.0, 1.0), Align::Min, &title.to_uppercase(), egui::FontId::new(12.0, ui::theme::medium()), TITLE).right()
}

impl Library {
    /// Fills the dynamic collections again when something they go by has changed.
    pub(crate) fn fill_dynamic(&mut self, ctx: &Ctx) {
        // Without the list of what is owned the games of the last time stay.
        if ctx.state.apps.is_none() || self.collections.iter().all(|c| c.dynamic.is_none()) {
            return;
        }
        let mut from = DefaultHasher::new();
        ctx.local.games.iter().for_each(|g| (g.app_id, g.last_played, g.playtime_minutes).hash(&mut from));
        self.custom.iter().for_each(|g| (g.id, &g.name).hash(&mut from));
        let from = Some(from.finish());
        let late = |asked: &Option<Instant>| asked.is_some_and(|t| t.elapsed() >= AGAIN);
        let again = ctx.state.online() && self.steam.filter.asked.values().any(late);
        if self.steam.filter.filled == from && !again {
            return;
        }
        self.steam.filter.filled = from;
        if again {
            self.steam.filter.asked.retain(|_, asked| !late(asked));
        }
        let rules = |c: &Collection| c.dynamic.as_ref().map(|d| Rules::read(&d.steam.filter).unwrap_or_default());
        let rules: Vec<Option<Rules>> = self.collections.iter().map(rules).collect();
        rules.iter().flatten().flat_map(Rules::choices).for_each(|c| self.ask_once(ctx, c));
        let rows = self.unsorted_rows(ctx);
        for (c, rules) in self.collections.iter_mut().zip(&rules) {
            let (Some(d), Some(rules)) = (&c.dynamic, rules) else { continue };
            // Until the answers are here, too.
            if !rules.choices().all(|c| c.answered(ctx.state)) {
                continue;
            }
            // An empty filter finds nothing, not everything.
            let sieve = (!rules.is_empty()).then(|| Sieve::new(rules, ctx.state, ctx.local));
            let found = rows.iter().filter(|r| sieve.as_ref().is_some_and(|s| s.passes(r))).map(|r| r.id);
            c.games = found.chain(d.added.iter().copied()).filter(|id| !d.steam.removed.contains(id)).collect();
        }
    }

    /// Asks for the games that a filter of a dynamic collection goes by, unless
    /// they are here or were asked for lately.
    fn ask_once(&mut self, ctx: &Ctx, choice: Choice) {
        let who = match choice {
            Played | Unplayed => ctx.state.steam_id,
            Friend(id) => id,
            _ => return,
        };
        let asked = &mut self.steam.filter.asked;
        if choice.answered(ctx.state) {
            asked.insert(who, None);
        } else if ctx.state.online() && !asked.contains_key(&who) {
            asked.insert(who, Some(Instant::now()));
            self.ask_for(ctx, choice);
        }
    }

    fn ask_for(&mut self, ctx: &Ctx, choice: Choice) {
        match choice {
            Friend(steam_id) => {
                ctx.send(Command::LoadFriendApps { steam_id });
                // What the friend lends to the player does not count.
                if ctx.state.family.is_none() {
                    self.load_family(ctx);
                }
            }
            _ => ctx.send(Command::LoadPlayerGames { steam_id: ctx.state.steam_id, language: i18n::language().steam_name().into() }),
        }
    }

    /// The name of a store tag, once Steam has sent them.
    fn tag_name(&self, tag: u32) -> Option<String> {
        self.steam.filter.names.as_ref()?.1.lock().unwrap().as_ref()?.get(&tag).cloned()
    }

    /// Asks for the names of the tags the first time, and again a minute after a failure.
    fn load_tag_names(&mut self) {
        let (Some(rt), Some(egui)) = (&self.rt, &self.egui) else { return };
        if self.steam.filter.names.as_ref().is_some_and(|(asked, names)| names.lock().unwrap().is_some() || asked.elapsed() < Duration::from_secs(60)) {
            return;
        }
        let names = TagNames::default();
        let (out, egui) = (names.clone(), egui.clone());
        let api = store::StoreClient::new("us", i18n::language().steam_name());
        rt.spawn(async move {
            match api.tag_names().await {
                Ok(all) => *out.lock().unwrap() = Some(all),
                Err(e) => tracing::warn!("names of the store tags: {e}"),
            }
            egui.request_repaint();
        });
        self.steam.filter.names = Some((Instant::now(), names));
    }

    /// The words for a filter.
    pub(super) fn choice_name(&self, choice: Choice, state: &client::State) -> String {
        let own = match choice {
            Tag(tag) => self.tag_name(tag),
            Friend(id) => Some(state.persona(id)).map(|p| p.nickname.filter(|n| !n.is_empty()).unwrap_or(p.name)),
            _ => None,
        };
        own.unwrap_or_else(|| choice.label().to_owned())
    }

    /// Only the games that a friend has too.
    pub(crate) fn steam_games_with(&mut self, friend: Option<SteamId>) {
        self.steam.filter.choices = friend.map(Friend).into_iter().collect();
        self.steam.filter.open = false;
    }

    fn set_choice(&mut self, ctx: &Ctx, choice: Choice, on: bool) {
        set(&mut self.steam.filter.choices, choice, on);
        if on && matches!(choice, Friend(_)) {
            self.ask_for(ctx, choice);
        }
    }

    /// The line of help for a filter.
    fn choice_help(&self, choice: Choice, state: &client::State) -> String {
        let name = self.choice_name(choice, state);
        match choice {
            Friend(id) if state.friend_apps.get(&id).is_some_and(|g| g.is_err()) => t!("You can't see this user's library. Make sure they share it with you, or try later.").to_owned(),
            Friend(_) if !state.online() => t!("Games that a friend also has. In offline mode, this information may be missing.").to_owned(),
            Friend(_) => t!("Games that {name} owns", name = name),
            // Steam has one text for all that has a name of its own, tag or not.
            Tag(_) | Eased(_) => t!("Apps that have the Steam tag {tag}.", tag = name),
            Language(_) => name,
            _ => choice.help().to_owned(),
        }
    }

    /// The filters that `mine` names, in lines from the left end of `room`,
    /// which is one line high. Returns the height they need.
    pub(super) fn chips(&mut self, ui: &mut Ui, ctx: &Ctx, room: Rect, mine: impl Fn(Choice) -> bool) -> f32 {
        let choices: Vec<Choice> = self.steam.filter.choices.iter().copied().filter(|c| mine(*c)).collect();
        let mut row = Chips::new(room);
        if let Some(choice) = self.choice_chips(ui, ctx, &mut row, &choices, true) {
            self.set_choice(ctx, choice, false);
        }
        row.height()
    }

    /// A chip for each of `choices`. Returns the one whose cross was clicked.
    pub(super) fn choice_chips(&mut self, ui: &mut Ui, ctx: &Ctx, row: &mut Chips, choices: &[Choice], cross: bool) -> Option<Choice> {
        if choices.iter().any(|c| matches!(c, Tag(_))) {
            self.load_tag_names();
        }
        let mut off = None;
        for &choice in choices {
            let name = self.choice_name(choice, ctx.state);
            let denied = matches!(choice, Friend(id) if ctx.state.friend_apps.get(&id).is_some_and(|g| g.is_err()));
            let faces = if let Friend(id) = choice { vec![art::avatar(ctx.state.persona(id).avatar_hash.as_deref())] } else { Vec::new() };
            let look = ChipLook { fill: if denied { hex(0x8f3636) } else { ON }, faces, cross, ..Default::default() };
            let (body, clicked) = row.add(ui, ("steam-chip", format!("{choice:?}")), &name, &look);
            s::tip_under(body, &self.choice_help(choice, ctx.state));
            if clicked {
                off = Some(choice);
            }
        }
        off
    }

    /// The panel, 42 points to the right of the left edge of its `button`. It
    /// grows out of that corner. A click beside it closes it.
    pub(super) fn filter_panel(&mut self, ui: &mut Ui, t: &Theme, ctx: &mut Ctx, button: Rect) {
        let id = egui::Id::unique("steam-library-filters");
        let k = ui.ctx().animate_bool_with_time(id, self.steam.filter.open, 0.21);
        if k == 0.0 {
            return;
        }
        let screen = ui.ctx().content_rect();
        let lists_open = egui::Popup::is_any_open(ui.ctx());
        if self.steam.filter.open {
            // Over everything else, so that the click does nothing more than close the panel.
            let veil = egui::Area::new(id.with("veil")).order(egui::Order::Foreground).fixed_pos(screen.min);
            let veil = veil.show(ui.ctx(), |ui| ui.allocate_rect(screen, Sense::click())).inner;
            if veil.clicked() && !lists_open {
                self.steam.filter.open = false;
            }
        }
        let corner = button.min + vec2(42.0, 0.0);
        let area = egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(corner).constrain(false).interactable(k == 1.0);
        let shown = area.show(ui.ctx(), |ui| {
            ui.set_opacity(k);
            let shadow = egui::Shadow { offset: [0, 2], blur: 9, spread: 1, color: Color32::BLACK };
            let tongue = Rect::from_min_size(button.min + vec2(30.0, 0.0), vec2(16.0, 32.0));
            let ground = ui.painter().add(egui::Shape::Noop);
            let room = screen.bottom() - 50.0 - corner.y;
            // The area would give it the size it had last.
            let inside = Rect::from_min_size(corner + vec2(24.0, 12.0), vec2(screen.width(), room - 26.0));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(inside));
            egui::ScrollArea::vertical().show(&mut inner, |ui| self.steam_filter_panel(ui, t, ctx));
            let rect = Rect::from_min_max(corner, inner.min_rect().max + vec2(24.0, 14.0));
            ui.allocate_rect(rect, Sense::hover());
            let fill = |rect: Rect, radius: u8| egui::Shape::rect_filled(rect, CornerRadius::same(radius), PANEL);
            ui.painter().set(ground, egui::Shape::Vec(vec![shadow.as_shape(rect, 4).into(), fill(rect, 4)]));
            // The tongue lies outside of the area.
            ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(screen).add(fill(tongue, 0));
        });
        let grown = egui::emath::TSTransform::from_translation(corner.to_vec2() * 0.9 * (1.0 - k)) * egui::emath::TSTransform::from_scaling(0.1 + 0.9 * k);
        ui.ctx().set_transform_layer(shown.response.layer_id, grown);
    }

    /// One line of the panel: a box and the name of the filter.
    fn choice_line(&mut self, ui: &mut Ui, ctx: &Ctx, at: egui::Pos2, choice: Choice) -> f32 {
        let name = self.choice_name(choice, ctx.state);
        let mut on = self.steam.filter.choices.contains(&choice);
        let mut line = ui.new_child(egui::UiBuilder::new().id_salt(name.as_str()).max_rect(Rect::from_min_size(at, vec2(400.0, LINE))));
        // Steam cuts a name after 280 points.
        line.set_clip_rect(Rect::from_min_size(at - vec2(4.0, 4.0), vec2(4.0 + 24.0 + 280.0, LINE + 8.0)).intersect(ui.clip_rect()));
        let resp = s::check_small(&mut line, &mut on, egui::RichText::new(name).color(TEXT));
        if resp.changed() {
            self.set_choice(ctx, choice, on);
        }
        let right = resp.rect.right();
        super::side::tip(resp, egui::RectAlign::RIGHT, &self.choice_help(choice, ctx.state));
        right
    }

    /// A title and its lines, from `at` down. Returns the right end of the longest one.
    fn choice_group(&mut self, ui: &mut Ui, ctx: &Ctx, at: egui::Pos2, title: &str, choices: &[Choice]) -> f32 {
        let right = group_title(ui, at + vec2(0.0, 8.0), title);
        let lines = choices.iter().enumerate();
        lines.fold(right, |right, (i, c)| right.max(self.choice_line(ui, ctx, at + vec2(0.0, 21.5 + i as f32 * LINE), *c)))
    }

    /// A drop list of the panel. `rest` is its name, and `none` the line that
    /// takes the choice back. Returns its right edge.
    #[allow(clippy::too_many_arguments)]
    fn choice_list(&mut self, ui: &mut Ui, ctx: &Ctx, at: egui::Pos2, width: f32, rest: &str, none: &str, choices: &[(Choice, &str)]) -> f32 {
        let now = choices.iter().find(|c| self.steam.filter.choices.contains(&c.0)).copied();
        let shown = now.map_or(rest, |c| c.1);
        let mut job = egui::text::LayoutJob::simple_singleline(shown.to_owned(), w::font(12.0), Color32::PLACEHOLDER);
        job.wrap = egui::text::TextWrapping::truncate_at_width(230.0 - 48.0);
        let text = ui.painter().layout_job(job);
        let rect = Rect::from_min_size(at, vec2(width.max(text.size().x.ceil() + 48.0).min(230.0), 30.0));
        let resp = ui.interact(rect, ui.scope_id().with(rest), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, shown));
        let (fill, color, arrow) = match now {
            Some(_) => (hex(0x639eff), Color32::WHITE, Color32::WHITE),
            None => (RAISED, if resp.hovered() { Color32::WHITE } else { hex(0xcccccc) }, hex(0x969696)),
        };
        ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
        s::galley(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), Align::Min, text, color);
        let tip = pos2(rect.right() - 14.0, rect.center().y + 1.0);
        let points = [vec2(-6.0, -3.0), vec2(0.0, 3.0), vec2(6.0, -3.0)].map(|d| tip + d);
        ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.5, arrow)));
        s::focus(ui, &resp, rect, 3);
        let list = s::List { fill: RAISED, pad: [6, 6], row: 28.0, indent: 5.0, text: 13.0 };
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        s::drop_list(&resp, list, |ui| {
            let most = ui.ctx().content_rect().height() - 60.0;
            egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
                if s::drop_row(ui, list, none, now.is_none()).clicked() {
                    self.steam.filter.choices.retain(|c| !choices.iter().any(|o| o.0 == *c || o.0.excludes(*c)));
                    ui.close();
                }
                for &(choice, name) in choices {
                    if s::drop_row(ui, list, name, now.is_some_and(|c| c.0 == choice)).clicked() {
                        self.set_choice(ctx, choice, true);
                        ui.close();
                    }
                }
            });
        });
        rect.right()
    }

    /// A title, a field to write in, what it finds in a list under it, and
    /// what was chosen. Returns where the chosen ones end.
    fn choice_search(&mut self, ui: &mut Ui, ctx: &Ctx, at: egui::Pos2, width: f32, tags: bool) -> f32 {
        let online = tags || ctx.state.online();
        let title = if tags { t!("Store tags") } else { t!("Friends|steam") };
        let hint = match (tags, online) {
            (true, _) => t!("enter a tag"),
            (_, true) => t!("enter a friend's name"),
            _ => t!("Filter by friends when connected to Steam"),
        };
        group_title(ui, at + vec2(0.0, 8.0), title);
        let rect = Rect::from_min_size(at + vec2(0.0, 23.0), vec2(width, 26.0));
        let id = ui.scope_id().with(("steam-find", tags));
        let over = ui.rect_contains_pointer(rect) && online;
        ui.painter().rect_filled(rect, CornerRadius::same(3), if over { hex(0x1e1f23) } else { Color32::from_black_alpha(64) });
        let text = Rect::from_min_max(rect.min + vec2(8.0, 0.0), rect.max - vec2(26.0, 0.0));
        let filter = &mut self.steam.filter;
        let value = if tags { &mut filter.tag } else { &mut filter.friend };
        let resp = ui.add_enabled_ui(online, |ui| field(ui, text, id, value, (hint, hex(0x969696)), 12.0)).inner;
        if !value.is_empty() && cross(ui, pos2(rect.right() - 14.0, rect.center().y), id.with("clear"), t!("Clear"), hex(0xaaaaaa)).clicked() {
            value.clear();
        }
        let wanted = value.trim().to_lowercase();
        let open = (resp.changed() || resp.gained_focus()) && !wanted.is_empty();
        let list = egui::Popup::from_response(&resp).anchor(rect).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let shadow = egui::Shadow { offset: [0, 2], blur: 9, spread: 1, color: Color32::BLACK };
        let frame = egui::Frame::new().fill(hex(0x636874)).corner_radius(4).inner_margin(Margin::symmetric(8, 4)).shadow(shadow);
        let found = if wanted.is_empty() { Vec::new() } else { self.find(ctx, tags, &wanted) };
        let list = list.open_memory(if open { Some(egui::SetOpenCommand::Bool(true)) } else if found.is_empty() { Some(egui::SetOpenCommand::Bool(false)) } else { None });
        list.frame(frame).gap(-2.0).width(width).show(|ui| {
            ui.set_min_width(width - 16.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for choice in found {
                let (_, line) = ui.allocate_space(vec2(width - 16.0, LINE));
                self.choice_line(ui, ctx, line.min, choice);
            }
        });
        // Those of the genres have their box above as well.
        let mine = |c| if tags { matches!(c, Tag(_)) } else { matches!(c, Friend(_)) };
        if !self.steam.filter.choices.iter().copied().any(mine) {
            return rect.bottom();
        }
        let room = Rect::from_min_size(rect.left_bottom(), vec2(width, 32.0));
        room.top() + self.chips(ui, ctx, room, mine)
    }

    /// Up to ten tags that games of the library have, the most frequent first,
    /// or up to six friends.
    fn find(&self, ctx: &Ctx, tags: bool, wanted: &str) -> Vec<Choice> {
        if !tags {
            let friends = ctx.state.friend_list().into_iter().filter_map(|p| {
                let names = [Some(p.name.to_lowercase()), p.nickname.map(|n| n.to_lowercase())];
                let place = names.iter().flatten().filter_map(|n| n.find(wanted)).min()?;
                Some((place > 0, Friend(p.steam_id)))
            });
            let mut friends: Vec<_> = friends.collect();
            friends.sort_by_key(|f| f.0);
            return friends.into_iter().map(|f| f.1).take(6).collect();
        }
        let mut count: HashMap<u32, usize> = HashMap::new();
        for tag in crate::builtin::listed(ctx.state, ctx.local).flat_map(|app| &app.tags) {
            *count.entry(*tag).or_default() += 1;
        }
        let mut found: Vec<(u32, usize)> = count.into_iter().filter(|(tag, _)| self.tag_name(*tag).is_some_and(|n| n.to_lowercase().contains(wanted))).collect();
        found.sort_by_key(|(tag, n)| (std::cmp::Reverse(*n), *tag));
        found.into_iter().take(10).map(|(tag, _)| Tag(tag)).collect()
    }

    /// The panel in the page of a dynamic collection. True once it has changed `choices`.
    pub(super) fn edit_choices(&mut self, ui: &mut Ui, ctx: &Ctx, choices: &mut Vec<Choice>) -> bool {
        let before = choices.clone();
        std::mem::swap(&mut self.steam.filter.choices, choices);
        self.filter_lines(ui, ctx, true);
        std::mem::swap(&mut self.steam.filter.choices, choices);
        *choices != before
    }

    /// What is in the panel.
    pub(crate) fn steam_filter_panel(&mut self, ui: &mut Ui, _t: &Theme, ctx: &Ctx) -> bool {
        self.filter_lines(ui, ctx, false);
        true
    }

    /// The lines of the panel. In a page it has no title and nothing to save,
    /// and the fields go over the whole width.
    fn filter_lines(&mut self, ui: &mut Ui, ctx: &Ctx, in_page: bool) {
        self.load_tag_names();
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        let top = ui.max_rect().min;
        let origin = top - vec2(0.0, if in_page { 32.0 } else { 0.0 });
        let at = |x: f32, y: f32| origin + vec2(x, y);
        if !in_page {
            s::line(ui.painter(), at(0.0, 14.0), Align::Min, t!("Library Filters"), egui::FontId::new(22.0, ui::theme::bold()), Color32::WHITE);
        }

        // Three columns, each as wide as its longest line.
        let players = self.choice_group(ui, ctx, at(0.0, 32.0), t!("Players|filter"), &PLAYERS);
        group_title(ui, at(0.0, 178.0), t!("Hardware support"));
        let names = [t!("Xbox Controller"), t!("DualShock Controller"), t!("DualSense Controller"), t!("Steam Input API")];
        let pads: Vec<_> = PADS.into_iter().zip(names).collect();
        let lists = self.choice_list(ui, ctx, at(0.0, 190.0), 230.0, t!("Gamepad Support"), t!("Any Gamepad Support"), &pads);
        let names = [t!("Verified Only"), t!("Verified and Playable"), t!("Verified, Playable, and Untested")];
        let deck: Vec<_> = DECK.into_iter().zip(names).collect();
        let lists = lists.max(self.choice_list(ui, ctx, at(0.0, 226.0), 230.0, t!("Steam Deck Support"), t!("All Games"), &deck));
        let hardware = HARDWARE.iter().enumerate().fold(lists, |right, (i, c)| right.max(self.choice_line(ui, ctx, at(0.0, 263.5 + i as f32 * LINE), *c)));

        let second = (players.max(hardware) + 34.0 - origin.x).round();
        let states = self.choice_group(ui, ctx, at(second, 32.0), t!("Play state|steam"), &STATES);
        let features = self.choice_group(ui, ctx, at(second, 170.0), t!("Features|steam"), &FEATURES);

        let third = (states.max(features) + 13.0 - origin.x).round();
        group_title(ui, at(third, 40.0), t!("Language"));
        let mut all: Vec<(Choice, &str)> = languages().iter().enumerate().map(|(i, l)| (Language(i), l.1)).collect();
        // The language of the interface comes first.
        all.sort_by_key(|c| c.0 != Language(languages().iter().position(|l| l.0 == i18n::language().steam_name()).unwrap_or(0)));
        let list = self.choice_list(ui, ctx, at(third, 52.0), 195.0, t!("Any language"), t!("Any language"), &all);
        let genres = self.choice_group(ui, ctx, at(third, 93.0), t!("Genre"), &GENRES);

        let width = if in_page { ui.available_width() } else { list.max(genres).ceil() - origin.x };
        let half = ((width - 24.0) / 2.0).floor();
        let tags = self.choice_search(ui, ctx, at(0.0, 367.0), half, true);
        let friends = self.choice_search(ui, ctx, at(half + 24.0, 367.0), half, false);
        let mut y = tags.max(friends) - origin.y;
        if self.steam.filter.eased {
            y += 12.0;
            for (left, right) in [((t!("Gameplay"), &GAMEPLAY[..]), (t!("Visual"), &VISUAL[..])), ((t!("Audio"), &AUDIO[..]), (t!("Input"), &INPUT[..]))] {
                self.choice_group(ui, ctx, at(0.0, y), left.0, left.1);
                self.choice_group(ui, ctx, at(half + 24.0, y), right.0, right.1);
                y += 32.0 + left.1.len().max(right.1.len()) as f32 * LINE;
            }
            y -= 8.0;
        }

        let text = ui.painter().layout_no_wrap(t!("View accessibility options").to_owned(), s::font_light(14.0), Color32::PLACEHOLDER);
        let rect = Rect::from_min_size(at(0.0, y + 30.0), vec2(12.0 + text.size().x.ceil() + 28.0, 36.0));
        let more = ui.interact(rect, ui.scope_id().with("steam-eased"), Sense::click());
        more.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.steam.filter.eased, t!("View accessibility options")));
        ui.painter().rect_filled(rect, CornerRadius::same(2), if more.hovered() { hex(0x5e5f68) } else { RAISED });
        s::galley(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), Align::Min, text, hex(0xdfe3e6));
        let down = if self.steam.filter.eased { -1.0 } else { 1.0 };
        for dy in [-2.5, 1.5] {
            let tip = pos2(rect.right() - 16.0, rect.center().y + 1.0 + dy * down);
            let points = [vec2(-2.5, -1.3 * down), vec2(0.0, 1.3 * down), vec2(2.5, -1.3 * down)].map(|d| tip + d);
            ui.painter().add(egui::Shape::line(points.to_vec(), Stroke::new(1.0, hex(0xdfe3e6))));
        }
        s::focus(ui, &more, rect, 2);
        if more.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.steam.filter.eased = !self.steam.filter.eased;
        }
        if !in_page && self.save_button(ui, pos2(origin.x + width, rect.center().y)) {
            self.save_choices(ctx);
        }
        ui.allocate_rect(Rect::from_min_max(top, pos2(origin.x + width, rect.bottom())), Sense::hover());
    }

    /// "Save as Dynamic Collection", dead while no filter is on. `at`: the middle of its right edge.
    fn save_button(&self, ui: &Ui, at: egui::Pos2) -> bool {
        let on = !self.steam.filter.choices.is_empty();
        let color = if on { hex(0xdfe3e6) } else { hex(0x9f9fa3) };
        let label = t!("Save as {icon}Dynamic Collection", icon = "\0");
        let (before, after) = label.split_once('\0').unwrap_or((&label, ""));
        let [before, after] = [before.trim_end(), after.trim_start()].map(|part| ui.painter().layout_no_wrap(part.to_owned(), s::font_light(14.0), color));
        // The glyph is 20 wide, with a space before it.
        let glyph = 25.0;
        let size = vec2((24.0 + before.size().x + glyph + after.size().x).ceil(), 32.0);
        let rect = Rect::from_min_size(pos2(at.x - size.x, at.y - 16.0), size);
        let resp = ui.interact(rect, ui.scope_id().with("steam-save"), if on { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, t!("Save as Dynamic Collection")));
        let k = ui.ctx().animate_bool_with_time(resp.id, on && resp.hovered(), 0.2);
        if on {
            s::sliding(ui.painter(), rect, hex(0x47bfff), hex(0x1a44c2), 0.25 * (1.0 - k), CornerRadius::same(2));
        } else {
            ui.painter().rect_filled(rect, CornerRadius::same(2), hex(0x4b6ea3));
        }
        let end = s::galley(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), Align::Min, before, color).right();
        let mark = Rect::from_min_size(pos2(end + 4.0, rect.center().y - 10.0), egui::Vec2::splat(20.0));
        glyphs::paint(ui, mark, glyphs::DYNAMIC, if on { color } else { Color32::from_white_alpha(27) });
        s::galley(ui.painter(), pos2(end + glyph, rect.center().y), Align::Min, after, color);
        s::focus(ui, &resp, rect, 2);
        let resp = s::tip_under(resp, t!("Filters fill a dynamic collection. New games that match are added to it automatically."));
        on && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }

    /// Asks for the name of a collection that the filters of the panel fill.
    fn save_choices(&mut self, ctx: &Ctx) {
        let mut filter = blank();
        store(&mut filter, &[], &self.steam.filter.choices);
        let names: Vec<String> = self.steam.filter.choices.iter().map(|c| self.choice_name(*c, ctx.state)).collect();
        let name = super::side::listing(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let name = if name.chars().count() <= super::dialogs::LONGEST_NAME { name } else { String::new() };
        self.steam.filter.open = false;
        self.naming = Some(Naming { name, filter: Some(filter), ..Default::default() });
    }
}

#[cfg(test)]
mod tests {
    use super::super::side::tests::Bench;
    use super::*;

    #[test]
    fn a_choice_takes_the_place_of_the_one_it_excludes() {
        let mut on = Vec::new();
        for choice in [Tag(19), Played, Xbox, Vr, Unplayed, DualSense, NotVr, Deck(3), Deck(0), Language(2), Language(0), Cards] {
            set(&mut on, choice, true);
        }
        assert_eq!(on, [DualSense, NotVr, Deck(0), Cards, Unplayed, Tag(19), Language(0)]);
        set(&mut on, Cards, false);
        assert!(!on.contains(&Cards));

        // One list for all ratings, of which the panel has only those of the Steam Deck.
        for other in [24, 25, 29, 34] {
            let mut on = vec![Other(2, other), Other(2, 10)];
            set(&mut on, Deck(3), true);
            assert_eq!(on, [Other(2, 10), Deck(3)], "{other}");
        }
    }

    #[test]
    fn a_game_has_to_meet_every_choice() {
        let app = |id, categories: &[u32]| model::OwnedApp { app_id: id, categories: categories.into(), tags: vec![19], languages: vec!["french".into()], deck: 2, ..Default::default() };
        let (portal, tilt) = (app(620, &[2, 28, 38]), app(1, &[2, 54]));
        let mut state = client::State { steam_id: 1, private_apps: Some([1].into()), ..Default::default() };
        let game = |id, minutes| model::PlayerGame { app_id: id, playtime_minutes: minutes, ..Default::default() };
        state.apply(&client::Event::PlayerGames { steam_id: 1, result: Ok(vec![game(620, 90), game(1, 0)]) });
        state.apply(&client::Event::FriendApps { steam_id: 7, result: Ok(vec![1]) });
        let local = local::LocalState::default();
        let found = |text: &str, choices: &[Choice]| {
            let rules = Rules::all(text, choices);
            let sieve = Sieve::new(&rules, &state, &local);
            [(&portal, "Portal 2"), (&tilt, "Tilt")].map(|(app, name)| sieve.passes(&Row { id: app.app_id, name: name.into(), owned: Some(app), ..Default::default() }))
        };
        for (text, choices, both) in [
            ("", &[][..], [true, true]),
            (" PORT", &[], [true, false]),
            ("620", &[], [true, false]),
            ("", &[SinglePlayer, Cooperative], [true, false]),
            ("", &[Xbox], [true, false]),
            ("", &[Vr], [false, true]),
            ("", &[NotVr], [true, false]),
            ("", &[Deck(3)], [false, false]),
            ("", &[Deck(2), Tag(19), Language(2)], [true, true]),
            ("", &[Language(0)], [false, false]),
            ("", &[Played], [true, false]),
            ("", &[Unplayed, Private], [false, true]),
            ("", &[Friend(7)], [false, true]),
            ("", &[Ready], [false, false]),
        ] {
            assert_eq!(found(text, choices), both, "{text:?} {choices:?}");
        }

        // A game that was added by hand has no rating and no categories.
        let by_hand = |choice: Choice| {
            let rules = Rules::all("", &[choice]);
            Sieve::new(&rules, &state, &local).passes(&Row { id: 9, name: "Tool".into(), custom: Some(0), ..Default::default() })
        };
        assert!([Deck(0), Other(2, 25), NotVr].into_iter().all(by_hand), "these only leave out");
        assert!(![Deck(2), Other(2, 24), Vr].into_iter().any(by_hand));
    }

    #[test]
    fn every_filter_is_found_again_in_the_format_of_steam() {
        let groups = [&PLAYERS[..], &STATES, &HARDWARE, &FEATURES, &GENRES, &PADS, &DECK, &GAMEPLAY, &VISUAL, &AUDIO, &INPUT];
        let more = (0..languages().len()).map(Language).chain([Friend(FIRST_ACCOUNT + 100), Other(2, 10), Other(2, 99), Other(5, 4000)]);
        let mut places = HashSet::new();
        for choice in groups.into_iter().flatten().copied().chain(more) {
            let (group, number) = choice.stored();
            assert_eq!(Choice::read(group, number), choice);
            assert!(places.insert((group, number)), "{choice:?} has the place of another one");
        }
        assert_eq!((Choice::read(7, 2), Choice::read(7, 30), Choice::read(7, 29)), (Language(2), Language(29), Other(7, 29)));
    }

    /// A filter of Steam with these numbers in some of its groups.
    fn filter(text: &str, groups: &[(usize, bool, &[u32])]) -> Value {
        let mut filter = blank();
        filter["strSearchText"] = text.into();
        for (group, one, numbers) in groups {
            filter["filterGroups"][group] = json!({ "rgOptions": numbers, "bAcceptUnion": one });
        }
        filter
    }

    fn dynamic(filter: Value, added: &[AppId], removed: &[AppId]) -> Collection {
        let steam = client::collections::Dynamic { filter, removed: removed.iter().copied().collect() };
        Collection::of("uc-dyn".into(), client::collections::Entry { name: "Mine".into(), games: added.iter().copied().collect(), dynamic: Some(steam) })
    }

    /// Games 1 to 4: the first two are installed, the first and the third were
    /// played, tag 19 is on the odd ones and tag 492 on the last two.
    fn library() -> super::super::bench::Bench {
        let mut bench = super::super::bench::Bench::new(&[(1, 90, 5), (2, 0, 0), (3, 10, 7), (4, 0, 0)], 2);
        for app in bench.state.apps.as_mut().unwrap().values_mut() {
            app.tags = [(19, app.app_id % 2 == 1), (492, app.app_id > 2)].into_iter().filter(|t| t.1).map(|t| t.0).collect();
        }
        bench
    }

    #[test]
    fn a_dynamic_collection_holds_what_its_filter_finds() {
        let mut bench = library();
        let mut found = |c: Collection| {
            bench.library.collections = vec![c];
            bench.library.steam.refill();
            bench.with(|library, ctx| library.fill_dynamic(ctx));
            bench.library.collections[0].games.iter().copied().collect::<Vec<_>>()
        };
        assert_eq!(found(dynamic(filter("", &[(4, false, &[19, 492])]), &[], &[])), [3], "all of a group");
        assert_eq!(found(dynamic(filter("", &[(4, true, &[19, 492])]), &[], &[])), [1, 3, 4], "one of a group");
        assert_eq!(found(dynamic(filter("", &[(4, true, &[19, 492]), (1, false, &[1])]), &[], &[])), [1], "and every group");
        assert_eq!(found(dynamic(filter("", &[(4, false, &[19])]), &[2], &[3])), [1, 2], "with those put in and without those taken out");
        assert_eq!(found(dynamic(filter("", &[(1, false, &[4])]), &[], &[])), [2, 4]);
        assert_eq!(found(dynamic(filter("me 4", &[]), &[], &[])), [4], "a text");
        assert_eq!(found(dynamic(blank(), &[2], &[])), [2], "an empty filter finds nothing");
        assert_eq!(found(dynamic(filter("", &[(2, false, &[15]), (1, false, &[4])]), &[], &[])), [2, 4], "all games of the list for the Steam Deck");
        assert_eq!(found(dynamic(filter("", &[(0, true, &[4])]), &[], &[])), [1, 2, 3, 4], "types do not count in a collection");
        assert_eq!(found(dynamic(filter("", &[(4, false, &[19]), (2, false, &[99])]), &[2], &[])), [2], "nothing meets an unknown filter");
        let mut later = filter("", &[(4, false, &[19])]);
        later["nFormatVersion"] = 3.into();
        assert_eq!(found(dynamic(later, &[2], &[])), [2], "a filter of another version");
    }

    #[test]
    fn a_dynamic_collection_follows_the_library() {
        let mut bench = library();
        bench.library.collections = vec![dynamic(filter("", &[(1, false, &[1]), (6, false, &[100])]), &[], &[])];
        bench.library.collections[0].games = [2].into();
        let friend = FIRST_ACCOUNT + 100;
        let games = |bench: &mut super::super::bench::Bench| {
            bench.with(|library, ctx| library.fill_dynamic(ctx));
            bench.library.collections[0].games.iter().copied().collect::<Vec<_>>()
        };
        // The games of the friend are asked for once; until then all stays as it was.
        bench.state.link = client::Link::Online;
        assert_eq!((games(&mut bench), games(&mut bench)), (vec![2], vec![2]));
        assert!(matches!(&bench.sent[..], [Command::LoadFriendApps { steam_id }, Command::LoadFamily { .. }] if *steam_id == friend));
        let hear = |bench: &mut super::super::bench::Bench, answer: client::Event| {
            bench.state.apply(&answer);
            bench.library.steam.on_event(&answer);
        };
        hear(&mut bench, client::Event::FriendApps { steam_id: friend, result: Ok(vec![1, 3]) });
        assert_eq!(games(&mut bench), [1]);
        // Installed meanwhile.
        bench.local.games.push(InstalledGame { app_id: 3, ..bench.local.games[0].clone() });
        assert_eq!(games(&mut bench), [1, 3]);

        // Game 1 is the friend's copy, of game 3 the player has one too.
        bench.state.phase = client::state::Phase::LoggedIn;
        let shared = |app_id, owners: &[SteamId]| model::SharedApp { app_id, owners: owners.into(), ..Default::default() };
        let family = |owners: &[SteamId], preferred: &[(AppId, SteamId)]| {
            let family = model::Family { shared_available: true, shared: vec![shared(1, owners), shared(3, &[0, friend])], preferred: preferred.into(), ..Default::default() };
            client::Event::Family { steam_id: 0, result: Ok(model::FamilyStatus { family: Some(family), ..Default::default() }) }
        };
        for (owners, preferred, wanted) in [(&[friend][..], &[][..], vec![3]), (&[8, friend], &[(1, 8)], vec![1, 3]), (&[8, friend], &[(1, friend)], vec![3])] {
            hear(&mut bench, family(owners, preferred));
            assert_eq!(games(&mut bench), wanted, "{owners:?} {preferred:?}");
        }
    }

    #[test]
    fn a_failed_request_changes_no_dynamic_collection() {
        let friend = FIRST_ACCOUNT + 100;
        let mut bench = library();
        bench.state.link = client::Link::Online;
        bench.library.collections = vec![dynamic(filter("", &[(1, false, &[4])]), &[], &[]), dynamic(filter("", &[(6, false, &[100])]), &[], &[])];
        for c in &mut bench.library.collections {
            c.games = [2].into();
        }
        bench.state.player_games.clear();
        let hear = |bench: &mut super::super::bench::Bench, answer: client::Event| {
            bench.state.apply(&answer);
            bench.library.steam.on_event(&answer);
            bench.sent.clear();
            bench.with(|library, ctx| library.fill_dynamic(ctx));
            [0, 1].map(|i| bench.library.collections[i].games.iter().copied().collect::<Vec<_>>())
        };
        let mine = |result| client::Event::PlayerGames { steam_id: 0, result };
        let theirs = |result| client::Event::FriendApps { steam_id: friend, result };
        let requests = |bench: &super::super::bench::Bench| bench.sent.iter().filter(|c| matches!(c, Command::LoadPlayerGames { .. } | Command::LoadFriendApps { .. })).count();

        bench.library.steam.on_event(&client::Event::LoggedIn { steam_id: 0, account: String::new() });
        assert_eq!(hear(&mut bench, mine(Err("timeout".into()))), [[2], [2]]);
        assert_eq!(requests(&bench), 1, "the library has asked for the player's own games at the sign-in");
        assert_eq!(hear(&mut bench, theirs(Err("timeout".into()))), [[2], [2]]);
        assert_eq!(requests(&bench), 0, "not at once");
        // An hour later both are asked for again, once.
        let hour = Instant::now().checked_sub(AGAIN).unwrap();
        bench.library.steam.filter.asked.values_mut().for_each(|t| *t = Some(hour));
        for wanted in [2, 0] {
            bench.sent.clear();
            bench.with(|library, ctx| library.fill_dynamic(ctx));
            assert_eq!(requests(&bench), wanted);
        }

        let played = model::PlayerGame { app_id: 1, playtime_minutes: 5, ..Default::default() };
        assert_eq!(hear(&mut bench, mine(Ok(vec![played]))), [vec![2, 3, 4], vec![2]]);
        assert_eq!(hear(&mut bench, theirs(Ok(vec![1, 4]))), [vec![2, 3, 4], vec![1, 4]]);
        assert_eq!(hear(&mut bench, mine(Err("timeout".into()))), [vec![2, 3, 4], vec![1, 4]]);
        assert_eq!(hear(&mut bench, theirs(Err("timeout".into()))), [vec![2, 3, 4], vec![1, 4]]);
        assert!(hear(&mut bench, theirs(Err("private".into())))[1].is_empty(), "nobody may see it any more");
        assert_eq!(requests(&bench), 0, "that is an answer");
    }

    #[test]
    fn a_dynamic_collection_goes_through_the_library_unchanged() {
        let mut spec = filter("", &[(4, true, &[19, 492])]);
        spec["later"] = json!({ "a": [1, null] });
        spec["filterGroups"][2]["weight"] = 2.into();
        spec["filterGroups"][2]["rgOptions"] = json!([99, "x"]);
        let theirs = dynamic(spec, &[2], &[3]).entry();
        let mut bench = library();
        bench.library.account = Some(1);
        bench.state.link = client::Link::Online;
        let all: client::collections::Collections = [("favorite", Default::default()), ("hidden", Default::default()), ("uc-dyn", theirs.clone())].map(|(id, e)| (id.to_string(), e)).into();
        bench.library.merge_steam_collections(all.clone());
        bench.with(|library, ctx| library.tick(ctx));
        let saved = bench.library.save().unwrap();
        let file: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(file["collections"], json!([]), "an older Aurora would write it to Steam without its filter");
        bench.library = Library { account: Some(1), ..Default::default() };
        bench.library.load(&saved);
        assert_eq!(bench.library.collections_local()["uc-dyn"], theirs);
        // What it held stays until it is filled again.
        bench.library.collections[0].games = [1, 2].into();
        bench.library.merge_steam_collections(all);
        assert_eq!(bench.library.collections[0].games, [1, 2].into());
        bench.with(|library, ctx| library.sync_collections(ctx));
        assert!(!bench.sent.iter().any(|c| matches!(c, Command::SaveSteamCollections { .. })), "nothing to write");

        // A game that is taken out and one that is put in are the only change.
        bench.library.collections[0].take(1);
        bench.library.collections[0].put(4);
        bench.with(|library, ctx| library.sync_collections(ctx));
        let Some(Command::SaveSteamCollections { save, delete }) = bench.sent.last() else { panic!("{:?}", bench.sent) };
        let mut wanted = theirs.clone();
        wanted.games.insert(4);
        wanted.dynamic.as_mut().unwrap().removed.insert(1);
        assert_eq!((save.len(), &save[0].base, &save[0].now, delete.len()), (1, &Some(theirs), &wanted, 0));
    }

    #[test]
    fn the_panel_changes_only_its_own_numbers_in_a_filter() {
        let mut spec = filter("", &[(2, false, &[7, 99]), (4, true, &[19])]);
        spec["filterGroups"][2]["rgOptions"].as_array_mut().unwrap().push("x".into());
        let before: Vec<Choice> = Rules::read(&spec).unwrap().choices().collect();
        let mut after = before.clone();
        set(&mut after, Vr, true);
        let was = spec.clone();
        assert!(store(&mut spec, &before, &after));
        assert_eq!(spec["filterGroups"][2]["rgOptions"], json!([7, 99, "x", 3]));
        let vr = after.clone();
        // The other one goes, because both cannot be on.
        set(&mut after, NotVr, true);
        store(&mut spec, &vr, &after);
        assert_eq!(spec["filterGroups"][2]["rgOptions"], json!([7, 99, "x", 26]));
        store(&mut spec, &after, &before);
        assert_eq!(spec, was);
        assert!(!store(&mut spec, &before, &before));

        // A filter from before there were languages gets the missing groups.
        let mut old = json!({ "nFormatVersion": 2, "strSearchText": "", "filterGroups": [{ "rgOptions": [], "bAcceptUnion": true }, {}] });
        assert!(store(&mut old, &[], &[Language(2), Played]));
        assert_eq!(Rules::read(&old).unwrap().sorted(), [Played, Language(2)]);
        assert_eq!((old["filterGroups"].as_array().unwrap().len(), &old["filterGroups"][1]["rgOptions"]), (8, &json!([3])));
    }

    #[test]
    fn every_filter_of_the_panel_has_a_name_and_a_line_of_help() {
        let groups = [&PLAYERS[..], &STATES, &HARDWARE, &FEATURES, &GENRES, &PADS, &DECK, &GAMEPLAY, &VISUAL, &AUDIO, &INPUT];
        for choice in groups.into_iter().flatten() {
            assert!(!choice.label().is_empty(), "{choice:?}");
            // Tags and accessibility have a text with their name.
            assert!(!choice.help().is_empty() || matches!(choice, Tag(_) | Eased(_)), "{choice:?}");
        }
    }

    #[test]
    fn the_chip_of_a_friend_has_room_for_the_picture() {
        let mut bench = Bench::new(&[620]);
        let friend = model::Persona { steam_id: 7, name: SinglePlayer.label().into(), ..Default::default() };
        bench.state.apply(&client::Event::Personas(vec![friend]));
        let mut width = |choice| {
            bench.library.steam.filter.choices = vec![choice];
            let shapes = bench.frame(0.2, vec![]);
            shapes.iter().find(|s| s.1 == ON && s.0.height() == 22.0).expect("a chip").0.width()
        };
        assert_eq!(width(Friend(7)), width(SinglePlayer) + 24.0);
        // The name of a friend is cut after 120 points, that of a filter is not.
        let long = model::Persona { steam_id: 7, name: Other(2, 25).label().into(), ..Default::default() };
        bench.state.apply(&client::Event::Personas(vec![long]));
        let mut width = |choice| {
            bench.library.steam.filter.choices = vec![choice];
            let shapes = bench.frame(0.2, vec![]);
            shapes.iter().find(|s| s.1 == ON && s.0.height() == 22.0).expect("a chip").0
        };
        assert_eq!(width(Friend(7)).width(), 30.0 + 120.0 + 20.0);
        assert!(width(Other(2, 25)).width() > 6.0 + 130.0 + 20.0);
        // The longest one ends before the cross that leaves the search, which begins at 195.
        let longest = width(Deck(0));
        assert!((185.0..=193.0).contains(&longest.right()), "{longest:?}");
    }

    #[test]
    fn the_panel_has_the_lines_and_the_colors_of_the_client() {
        let mut bench = Bench::new(&[620]);
        bench.library.steam.filter.open = true;
        // The panel grows out of its corner.
        (0..4).for_each(|_| _ = bench.frame(0.2, vec![]));
        let shapes = bench.frame(0.2, vec![]);
        let panel = shapes.iter().find(|s| s.1 == PANEL && s.0.width() > 100.0).expect("the panel").0;
        assert_eq!((panel.min, panel.height()), (pos2(261.0, 166.0), 508.0));
        let mut lists: Vec<_> = shapes.iter().filter(|s| s.1 == RAISED && s.0.height() == 30.0).map(|s| s.0.top()).collect();
        lists.sort_by(f32::total_cmp);
        assert_eq!(lists, [230.0, 368.0, 404.0]);
        let mut boxes: Vec<_> = shapes.iter().filter(|s| s.0.size() == vec2(16.0, 16.0) && s.0.left() == 285.0).map(|s| s.0.top()).collect();
        boxes.dedup();
        assert_eq!(boxes, [234.0, 255.0, 276.0, 297.0, 444.0, 465.0, 486.0, 507.0]);

        // The chosen filters go into a new collection.
        bench.library.steam.filter.choices = vec![Cooperative, Unplayed, Tag(19)];
        let shapes = bench.frame(0.2, vec![]);
        let access = shapes.iter().find(|s| s.1 == RAISED && s.0.height() == 36.0).expect("the button at the left").0;
        bench.click(pos2(panel.right() - 60.0, access.center().y));
        let naming = bench.library.naming.take().expect("the question for its name");
        let filter = naming.filter.unwrap();
        assert_eq!(filter["filterGroups"].as_array().unwrap().iter().map(|g| g["rgOptions"].to_string()).collect::<Vec<_>>(), ["[]", "[4]", "[9]", "[]", "[19]", "[]", "[]", "[]", "[]"]);
        bench.library.steam.filter.choices.clear();
        bench.library.steam.filter.open = true;
        (0..4).for_each(|_| _ = bench.frame(0.2, vec![]));

        // A click beside it closes it and does nothing else.
        let at = pos2(120.0, 246.0);
        bench.click(at);
        assert!(!bench.library.steam.filter.open);
        assert_eq!(bench.library.selected, None);
    }
}
