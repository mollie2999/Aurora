//! The chats of the demo with all that Steam's markup can say, and what Steam's
//! servers would answer in them: they turn what is typed into markup.

use super::{BASE, ME};
use client::{Command, Event};
use model::chat::{Emoticons, Owned};
use model::{ChatMessage, MessageReaction, SteamId};

/// Quartz, who has no other history.
const PLAYFUL: SteamId = BASE + 103;
/// Wren, who shares links.
const LINKS: SteamId = BASE + 123;

/// The emoticons are Steam's own ones, whose pictures are public.
fn emoticons(now: u64) -> Emoticons {
    let owned = |name: &str, app_id, last_used: u64, received: u64| Owned {
        name: name.into(),
        app_id,
        last_used: if last_used > 0 { now - last_used } else { 0 },
        received: now - received,
    };
    const YEAR: u64 = 365 * 86_400;
    Emoticons {
        emoticons: vec![
            owned("steamhappy", 753, 3_600, 3 * YEAR),
            owned("steamsad", 753, 0, 3 * YEAR),
            owned("steamthumbsup", 753, 600, 3 * YEAR),
            owned("steamthumbsdown", 753, 0, 3 * YEAR),
            owned("steamfacepalm", 753, 5 * 86_400, 3 * YEAR),
            owned("steammocking", 753, 0, 3 * YEAR),
            owned("steambored", 753, 0, 3 * YEAR),
            owned("steamsalty", 753, 9 * 86_400, 3 * YEAR),
            owned("steamthis", 753, 0, 3 * YEAR),
            owned("cozybethesda", 1145360, 0, YEAR),
            owned("luv", 413150, 40 * 86_400, YEAR),
            owned("summerghost", 367520, 0, 2 * 86_400),
            owned("ss2heart", 620, 0, YEAR),
            owned("lunar2019piginablanket", 753, 0, 2 * YEAR),
        ],
        stickers: vec![owned("SteamHappy", 753, 86_400, YEAR), owned("Lunar2020RatInABlanket", 753, 0, YEAR), owned("Dog", 753, 0, YEAR)],
        effects: ["balloons", "confetti", "firework", "goldfetti", "lny2020_lanterns", "snow", "snowball"].map(|name| owned(name, 753, 0, YEAR)).to_vec(),
    }
}

pub fn history(now: u64) -> Event {
    let reaction = |reaction_type, reaction: &str, count, reacted| MessageReaction { reaction_type, reaction: reaction.into(), count, reacted };
    let said = [
        (ME, 7_400, "🎉😀", vec![]),
        (PLAYFUL, 7_300, "raid at eight? [emoticon]steamhappy[/emoticon] bring the [emoticon]cozybethesda[/emoticon] build, and read https://store.steampowered.com/app/620/ first", vec![]),
        (ME, 7_200, "[emoticon]steamthumbsup[/emoticon]", vec![reaction(1, ":steamhappy:", 1, false)]),
        (ME, 7_190, "/me sharpens the axe", vec![]),
        (PLAYFUL, 7_000, "do not look: [spoiler]the last boss is his [emoticon]summerghost[/emoticon] brother[/spoiler]", vec![reaction(1, ":steamfacepalm:", 2, true), reaction(2, "SteamHappy", 1, false)]),
        (PLAYFUL, 6_990, "[quote]wipe at 2 %[/quote]never again", vec![]),
        (ME, 1_900, r#"[random min="1" max="100" result="39"][/random]"#, vec![]),
        (PLAYFUL, 1_880, r#"[flip result="heads"][/flip]"#, vec![]),
        (PLAYFUL, 1_870, "[code]if loot.is_epic() { run(); }[/code]", vec![]),
        (ME, 400, r#"[sticker type="SteamHappy" limit="0"][/sticker]"#, vec![]),
        (PLAYFUL, 300, r#"[roomeffect type="confetti"][/roomeffect]"#, vec![]),
        (PLAYFUL, 290, r"see you [then], [url=https://steamcommunity.com]the page[/url] has the list", vec![reaction(1, ":steamthumbsup:", 1, true)]),
    ];
    let messages = said.into_iter().map(|(from, ago, raw, reactions)| ChatMessage { reactions, ..ChatMessage::new(PLAYFUL, from, raw, (now - ago, 0)) }).collect();
    Event::History { friend: PLAYFUL, messages }
}

/// What Steam makes of links: cards, an address that its filter took out, and one
/// that hides behind another.
pub fn links(now: u64) -> Event {
    let trade = format!(r#"[tradeofferlink url="https://steamcommunity.com/tradeoffer/new/?partner={0}&token=Demo0000" partner="{0}"][/tradeofferlink]"#, model::steam_id_to_account(LINKS));
    let said = [
        (LINKS, 900, "[steamstore app=620]https://store.steampowered.com/app/620/[/steamstore]"),
        (LINKS, 890, "this one was on sale last week"),
        (ME, 800, "somebody sent me [filteredurl=http://steam-gifts.example/login]{LINK REMOVED}[/filteredurl]"),
        (LINKS, 700, "never sign in at [url=https://steamcommunity.com.example.org/login]steamcommunity.com/login[/url]"),
        (LINKS, 500, r#"[og url="https://www.example.org/portal-maps" title="The best maps for two players" desc="Twelve test chambers that need a friend, with the tricks that nobody tells you about." img="https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/header.jpg"][/og]"#),
        (LINKS, 300, &trade),
    ];
    let messages = said.into_iter().map(|(from, ago, raw)| ChatMessage::new(LINKS, from, raw, (now - ago, 0))).collect();
    Event::History { friend: LINKS, messages }
}

/// Sable and Tamsin, who are in a game and invite to it. Tamsin's second
/// invitation is for Remote Play Together and ends the one before.
pub fn invitations(now: u64) -> [Event; 2] {
    let sable = (
        BASE + 121,
        vec![(BASE + 121, 400, "we need a fifth"), (BASE + 121, 380, r#"[gameinvite appid="730" connect="+connect_lobby 109775240000000001"][/gameinvite]"#)],
    );
    let tamsin = (
        BASE + 122,
        vec![
            (ME, 90_000, r#"[gameinvite appid="620" connect="" remoteplay="demo=1"][/gameinvite]"#),
            (BASE + 122, 700, "the new barn is up, come and see"),
            (BASE + 122, 690, r#"[gameinvite appid="413150" connect="+connect_lobby 109775240000000002"][/gameinvite]"#),
            (ME, 500, "I don't have it on this computer"),
            (BASE + 122, 240, r#"[gameinvite appid="413150" connect="" remoteplay="demo=1&restricted_countries="][/gameinvite]"#),
        ],
    );
    [sable, tamsin].map(|(friend, said)| {
        let messages = said.into_iter().map(|(from, ago, raw)| ChatMessage::new(friend, from, raw, (now - ago, 0))).collect();
        Event::History { friend, messages }
    })
}

/// What Steam makes of a message that comes in as markup.
pub fn answer(sent: &str, now: u64) -> String {
    let (command, rest) = sent.split_once(' ').unwrap_or((sent, ""));
    match command {
        "/sticker" => format!(r#"[sticker type="{rest}" limit="0"][/sticker]"#),
        "/roomeffect" => format!(r#"[roomeffect type="{rest}"][/roomeffect]"#),
        "/spoiler" | "/quote" | "/code" | "/pre" => format!("[{0}]{rest}[/{0}]", &command[1..]),
        // The page and the picture are invented; Steam's servers ask Giphy.
        "/giphy" => format!(r#"[img src="https://giphy.com/gifs/demo" thumbnail_src="https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/header.jpg" giphy_search="{rest}"][/img]"#),
        "/flip" => format!(r#"[flip result="{}"][/flip]"#, if now % 2 == 0 { "heads" } else { "tails" }),
        "/random" => {
            let (min, max) = rest.split_once('-').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))).unwrap_or((1, rest.trim().parse().unwrap_or(100)));
            let max: u64 = u64::max(max, min);
            format!(r#"[random min="{min}" max="{max}" result="{}"][/random]"#, min + now * 7 % (max - min + 1))
        }
        _ => emoticons(now).emoticons.iter().fold(sent.to_owned(), |text, e| text.replace(&format!(":{}:", e.name), &format!("[emoticon]{}[/emoticon]", e.name))),
    }
}

/// What Steam answers to the commands about reactions and emoticons.
pub fn events(cmd: &Command, now: u64) -> Option<Event> {
    Some(match cmd.clone() {
        Command::LoadEmoticons => Event::Emoticons(emoticons(now)),
        Command::UpdateFriendReaction { friend, timestamp, ordinal, reaction_type, reaction, add } => Event::MessageReaction { friend, timestamp, ordinal, reaction_type, reaction, reactor: ME, is_add: add },
        Command::UpdateGroupReaction { group_id, chat_id, timestamp, ordinal, reaction_type, reaction, add } => {
            Event::GroupMessageReaction { group_id, chat_id, timestamp, ordinal, reaction_type, reaction, reactor: ME, is_add: add }
        }
        Command::LoadReactors { reaction, .. } => Event::Reactors { reaction, people: vec![BASE + 100, BASE + 101, ME] },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::chat::{Part, rich};

    #[test]
    fn commands_come_back_as_markup() {
        let part = |sent: &str| rich(&answer(&model::chat::escape(sent), 1_800_000_000)).remove(0);
        assert_eq!(part("/sticker Dog"), Part::Sticker("Dog".into()));
        assert_eq!(part("/roomeffect snow"), Part::Effect("snow".into()));
        assert_eq!(part("/flip"), Part::Flip(true));
        assert_eq!(part("/random 5-6"), Part::Random { min: 5, max: 6, result: 5 });
        assert_eq!(part("/random"), Part::Random { min: 1, max: 100, result: 1 });
        assert_eq!(part("/spoiler [b]"), Part::Spoiler(vec![Part::Text("[b]".into())]));
        assert_eq!(rich(&answer("at 12:30:45 :steamhappy: :not_mine:", 1_800_000_000)), [Part::Text("at 12:30:45 ".into()), Part::Emoticon("steamhappy".into()), Part::Text(" :not_mine:".into())]);
    }
}
