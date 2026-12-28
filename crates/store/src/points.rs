//! The Points Shop's catalog (Steam's `ILoyaltyRewardsService`). Browsing it
//! needs no sign-in; the points balance and buying do, and aren't here.

use crate::{Result, StoreClient};
use model::AppId;
use serde::Deserialize;

const API: &str = "https://api.steampowered.com/ILoyaltyRewardsService/QueryRewardItems/v1/";
/// Where the items' pictures live, under the game's app id.
const IMAGES: &str = "https://shared.fastly.steamstatic.com/community_assets/images/items";

/// Kinds of items (Steam's community item classes).
pub mod class {
    pub const BACKGROUND: u32 = 3;
    pub const EMOTICON: u32 = 4;
    pub const PROFILE: u32 = 8;
    pub const STICKER: u32 = 11;
    pub const CHAT_EFFECT: u32 = 12;
    pub const MINI_BACKGROUND: u32 = 13;
    pub const AVATAR_FRAME: u32 = 14;
    pub const AVATAR: u32 = 15;
    pub const KEYBOARD: u32 = 16;
    pub const STARTUP_MOVIE: u32 = 17;
    /// Aurora's number for the bundles, which have no kind of their own.
    pub const BUNDLE: u32 = 0;
}

/// What the shop sells besides single items: several of them for less, put
/// together by somebody or by Steam.
const BUNDLES: [u32; 2] = [5, 6];

/// One item you can get with points.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RewardItem {
    pub defid: u64,
    /// The game it comes from.
    pub app_id: AppId,
    /// What kind of item ([`class`]).
    pub class: u32,
    /// Its number among the items of its game: an item that somebody owns has the same.
    pub item_type: u32,
    pub name: String,
    pub description: String,
    /// Price in points.
    pub cost: u64,
    /// Its picture (empty if Steam has none).
    pub image: String,
    /// The small one: as it stands in a chat, or the avatar itself.
    pub small: String,
    pub animated: bool,
    /// The items of a bundle, or those that come with a game profile.
    pub items: Vec<u64>,
    /// A bundle, whose price is that of the items that are missing, less this percentage.
    pub bundle: Option<u32>,
}

impl RewardItem {
    /// The picture that shows the item in use: of stickers, frames and avatars the
    /// small one, which moves. Their large one stands still on a black ground.
    pub fn in_use(&self) -> &str {
        let moves = matches!(self.class, class::STICKER | class::AVATAR_FRAME | class::AVATAR);
        if moves && !self.small.is_empty() { &self.small } else { &self.image }
    }

    /// Steam's order for the items of a bundle: game profiles, then from avatars to backgrounds.
    pub fn in_bundle(&self) -> impl Ord + use<> {
        (self.class != class::PROFILE, std::cmp::Reverse(self.class))
    }

    /// What a bundle costs somebody who doesn't own `missing` yet, as Steam works it out.
    pub fn bundle_cost<'a>(discount: u32, missing: impl IntoIterator<Item = &'a RewardItem>) -> u64 {
        (missing.into_iter().map(|i| i.cost).sum::<u64>() * u64::from(100 - discount.min(100))).div_ceil(100)
    }
}

/// One page of the catalog.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RewardPage {
    pub items: Vec<RewardItem>,
    /// How many match in all.
    pub total: u64,
    /// For the next page; `None` at the end.
    pub next: Option<String>,
}

#[derive(Deserialize)]
struct Raw {
    response: RawResponse,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawResponse {
    definitions: Vec<RawDef>,
    total_count: u64,
    next_cursor: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawDef {
    appid: AppId,
    defid: u64,
    r#type: u32,
    community_item_class: u32,
    community_item_type: u32,
    point_cost: String,
    community_item_data: RawData,
    bundle_defids: Vec<u64>,
    bundle_discount: u32,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawData {
    item_title: String,
    item_name: String,
    item_description: String,
    item_image_large: String,
    item_image_small: String,
    animated: bool,
}

impl StoreClient {
    /// Points Shop items of the given kinds (all kinds when empty), from
    /// the given games (any game when empty), `count` at a time from
    /// `cursor` (`None`: the first page).
    pub async fn reward_items(&self, classes: &[u32], apps: &[AppId], cursor: Option<&str>, count: u32) -> Result<RewardPage> {
        let mut q: Vec<(String, String)> = vec![("count".into(), count.to_string()), ("language".into(), self.language.clone())];
        q.extend(kinds(classes));
        for (i, a) in apps.iter().enumerate() {
            q.push((format!("appids[{i}]"), a.to_string()));
        }
        if let Some(c) = cursor {
            q.push(("cursor".into(), c.to_string()));
        }
        self.rewards(&q).await
    }

    /// These items as they are now.
    pub async fn rewards_by_id(&self, ids: &[u64]) -> Result<Vec<RewardItem>> {
        let mut items = Vec::new();
        // Steam answers with 100 at most, and some bundles have more.
        for some in ids.chunks(100) {
            items.extend(self.rewards(&by_id(some, &self.language)).await?.items);
        }
        Ok(items)
    }

    async fn rewards(&self, q: &[(String, String)]) -> Result<RewardPage> {
        let raw: Raw = self.http.get(API).query(q).send().await?.error_for_status()?.json().await?;
        Ok(page(raw.response))
    }
}

fn kinds(classes: &[u32]) -> Vec<(String, String)> {
    let (key, numbers) = if classes == [class::BUNDLE] { ("reward_types", &BUNDLES[..]) } else { ("community_item_classes", classes) };
    numbers.iter().enumerate().map(|(i, n)| (format!("{key}[{i}]"), n.to_string())).collect()
}

fn by_id(ids: &[u64], language: &str) -> Vec<(String, String)> {
    // The items of a game profile are sold with it only, and Steam names those when asked.
    let mut q = vec![("count".into(), ids.len().to_string()), ("language".into(), language.to_owned()), ("include_direct_purchase_disabled".into(), "true".into())];
    q.extend(ids.iter().enumerate().map(|(i, id)| (format!("definitionids[{i}]"), id.to_string())));
    q
}

/// The address of an item's picture, "" when it has none.
pub fn picture(app: AppId, file: &str) -> String {
    if file.is_empty() { String::new() } else { format!("{IMAGES}/{app}/{file}") }
}

fn page(r: RawResponse) -> RewardPage {
    let items = r
        .definitions
        .into_iter()
        .map(|d| {
            let data = d.community_item_data;
            let file = if data.item_image_large.is_empty() { &data.item_image_small } else { &data.item_image_large };
            RewardItem {
                defid: d.defid,
                app_id: d.appid,
                class: d.community_item_class,
                item_type: d.community_item_type,
                image: picture(d.appid, file),
                small: picture(d.appid, &data.item_image_small),
                // The other name of a bundle is one that Steam doesn't show.
                name: if data.item_title.is_empty() && !BUNDLES.contains(&d.r#type) { data.item_name } else { data.item_title },
                description: data.item_description,
                cost: d.point_cost.parse().unwrap_or(0),
                animated: data.animated,
                items: d.bundle_defids,
                bundle: BUNDLES.contains(&d.r#type).then_some(d.bundle_discount),
            }
        })
        .collect();
    RewardPage { items, total: r.total_count, next: r.next_cursor.filter(|c| !c.is_empty()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_page() {
        let json = r#"{"response":{"definitions":[{"appid":2986370,"defid":4118398,"type":1,"community_item_class":3,"point_cost":"500","community_item_data":{"item_name":"Golden Hour","item_title":"Golden Hour","item_description":"Sun down.","item_image_large":"62e7.jpg","animated":false}}],"total_count":158149,"count":1,"next_cursor":"AoJ4"}}"#;
        let raw: Raw = serde_json::from_str(json).unwrap();
        let p = page(raw.response);
        assert_eq!(p.total, 158149);
        assert_eq!(p.next.as_deref(), Some("AoJ4"));
        let i = &p.items[0];
        assert_eq!((i.app_id, i.class, i.cost, i.name.as_str()), (2986370, class::BACKGROUND, 500, "Golden Hour"));
        assert!(i.image.ends_with("/2986370/62e7.jpg"));
        assert_eq!((i.small.as_str(), i.bundle), ("", None));
    }

    #[test]
    fn items_that_are_not_sold_alone_are_asked_for_too() {
        let q = by_id(&[4157049, 4157050], "french");
        let has = |k: &str, v: &str| q.iter().any(|p| (p.0.as_str(), p.1.as_str()) == (k, v));
        assert_eq!(kinds(&[class::BUNDLE]), [("reward_types[0]".to_owned(), "5".to_owned()), ("reward_types[1]".to_owned(), "6".to_owned())]);
        assert_eq!(kinds(&[class::STICKER]), [("community_item_classes[0]".to_owned(), "11".to_owned())]);
        assert!(has("definitionids[1]", "4157050") && has("include_direct_purchase_disabled", "true") && has("count", "2"));
    }

    #[test]
    fn a_bundle_costs_what_is_missing_less_its_discount() {
        let json = r#"{"response":{"definitions":[
            {"appid":5612210,"defid":9,"type":6,"community_item_class":0,"point_cost":"0","community_item_data":{"item_name":"Internal","item_title":""},"bundle_defids":[1,2,3],"bundle_discount":10},
            {"appid":5612210,"defid":1,"type":1,"community_item_class":4,"community_item_type":16,"point_cost":"100","community_item_data":{"item_name":":snow:","item_image_small":"a.png","item_image_large":"b.png"}}]}}"#;
        let raw: Raw = serde_json::from_str(json).unwrap();
        let [bundle, item] = &page(raw.response).items[..] else { panic!() };
        assert_eq!((bundle.bundle, bundle.name.as_str(), &bundle.items[..]), (Some(10), "", &[1, 2, 3][..]));
        let mut order = [class::STICKER, class::AVATAR, class::PROFILE, class::BACKGROUND].map(|class| RewardItem { class, ..Default::default() });
        order.sort_by_key(|i| i.in_bundle());
        assert_eq!(order.map(|i| i.class), [class::PROFILE, class::AVATAR, class::STICKER, class::BACKGROUND]);
        assert_eq!((item.item_type, item.name.as_str(), item.bundle), (16, ":snow:", None));
        assert!(item.small.ends_with("/a.png") && item.image.ends_with("/b.png"));
        assert_eq!((item.in_use(), RewardItem { class: class::STICKER, ..item.clone() }.in_use()), (item.image.as_str(), item.small.as_str()));
        // Steam rounds up: 90 % of 100 + 501.
        assert_eq!(RewardItem::bundle_cost(10, [item, &RewardItem { cost: 501, ..Default::default() }]), 541);
        assert_eq!(RewardItem::bundle_cost(10, []), 0);
    }
}
