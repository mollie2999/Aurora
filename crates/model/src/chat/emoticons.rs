//! The emoticons, stickers and effects that an account owns.

use super::markup::{Part, rich};
use crate::AppId;
use serde::{Deserialize, Serialize};

/// What Steam's list of them says, in Steam's order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Emoticons {
    pub emoticons: Vec<Owned>,
    pub stickers: Vec<Owned>,
    pub effects: Vec<Owned>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Owned {
    /// Without colons.
    pub name: String,
    /// The game it came with.
    pub app_id: AppId,
    /// Seconds since 1970; 0 for never.
    pub last_used: u64,
    pub received: u64,
}

impl Owned {
    /// Nobody has used it since it came, less than a week ago.
    pub fn is_new(&self, now: u64) -> bool {
        self.last_used == 0 && self.received + 7 * 86_400 > now
    }
}

/// The ones used or received last, at most 50 as in Steam.
pub fn recent(list: &[Owned], now: u64) -> Vec<&Owned> {
    let mut found: Vec<_> = list.iter().filter(|e| e.last_used > 0 || e.is_new(now)).collect();
    found.sort_by_key(|e| std::cmp::Reverse(if e.last_used > 0 { e.last_used } else { e.received }));
    found.truncate(50);
    found
}

impl Emoticons {
    /// Up to ten emoticons for the beginning of a name, in Steam's order: first
    /// the recent ones, then all that begin with it, then those that contain it.
    pub fn complete(&self, typed: &str, now: u64) -> Vec<&Owned> {
        let typed = typed.to_lowercase();
        let recent = recent(&self.emoticons, now);
        let mut found: Vec<&Owned> = Vec::new();
        for begins in [true, false] {
            for e in recent.iter().copied().chain(&self.emoticons) {
                let name = e.name.to_lowercase();
                if (if begins { name.starts_with(&typed) } else { name.contains(&typed) }) && !found.iter().any(|f| f.name == e.name) {
                    found.push(e);
                    if found.len() == 10 {
                        return found;
                    }
                }
            }
        }
        found
    }

    /// Takes note of what a message or reaction of one's own used.
    pub fn used(&mut self, sticker: bool, name: &str, at: u64) {
        let list = if sticker { &mut self.stickers } else { &mut self.emoticons };
        if let Some(e) = list.iter_mut().find(|e| e.name == name) {
            e.last_used = e.last_used.max(at);
        }
    }

    /// [`Self::used`] for all that is in a message.
    pub fn used_in(&mut self, raw: &str, at: u64) {
        self.used_by(&rich(raw), at);
    }

    fn used_by(&mut self, parts: &[Part], at: u64) {
        for part in parts {
            match part {
                Part::Emoticon(name) => self.used(false, name, at),
                Part::Sticker(name) => self.used(true, name, at),
                Part::Spoiler(inside) | Part::Quote(inside) | Part::Me(inside) => self.used_by(inside, at),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_ones_come_first() {
        let now = 1_000_000_000;
        let owned = |name: &str, last_used, received| Owned { name: name.into(), last_used, received, ..Default::default() };
        let mut e = Emoticons {
            emoticons: vec![owned("old", 0, 5), owned("asteam", 0, 5), owned("SteamSad", now - 50, 5), owned("steamhappy", now - 90, 5), owned("steamnew", 0, now - 3_600), owned("steamlast", 0, 5)],
            stickers: vec![owned("Sticker_Hi", 0, 5)],
            ..Default::default()
        };
        let names = |list: Vec<&Owned>| list.into_iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(recent(&e.emoticons, now)), ["SteamSad", "steamhappy", "steamnew"]);
        assert_eq!(names(e.complete("ste", now)), ["SteamSad", "steamhappy", "steamnew", "steamlast", "asteam"]);
        assert!(e.complete("nothing", now).is_empty());
        e.used_in("[spoiler][emoticon]steamlast[/emoticon][/spoiler] :old: [emoticon]not_mine[/emoticon]", now);
        e.used_in(r#"[sticker type="Sticker_Hi" limit="0"][/sticker]"#, now);
        assert_eq!(names(recent(&e.emoticons, now)), ["steamlast", "SteamSad", "steamhappy", "steamnew"]);
        assert_eq!(names(recent(&e.stickers, now)), ["Sticker_Hi"]);
        assert!(e.emoticons[4].is_new(now) && !e.emoticons[4].is_new(now + 7 * 86_400));
        assert_eq!(names(recent(&vec![owned("a", 1, 0); 60], now)).len(), 50);
    }
}
