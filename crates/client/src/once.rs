//! What Steam does not take back: a game given up, points spent, cards made
//! into a badge. Each of these is sent once, for one click of the user, and
//! nothing here sends one again. After a lost answer the only thing asked is
//! what the account has now.

use crate::market::Web;
use model::{AppId, SteamId};
use net::Connection;
use proto::webui::*;
use serde_json::Value;
use store::points::{RewardItem, class};

const COMMUNITY: &str = "https://steamcommunity.com";
/// Steam's result when its own servers waited too long for each other.
const TIMED_OUT: i32 = 16;

/// How a request ended that Steam didn't say yes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// Steam refused, with this result (0: without one). Nothing has changed.
    Refused(i32),
    /// No answer came, and what the account has shows that Steam didn't do it.
    Nothing,
    /// No answer came: it may have happened.
    Unknown,
}

fn miss(e: net::Error) -> Miss {
    match e {
        net::Error::EResult(code, _) if code != TIMED_OUT => Miss::Refused(code),
        _ => Miss::Unknown,
    }
}

/// Take a game off the account. Steam sends the new list of licenses by itself.
pub(crate) async fn give_up(conn: &Connection, app: AppId) -> Result<(), Miss> {
    let req = CUserAccountCancelLicenseForAppRequest { appid: Some(app) };
    conn.call::<_, CUserAccountCancelLicenseForAppResponse>("UserAccount.CancelLicenseForApp#1", &req).await.map(|_| ()).map_err(miss)
}

/// Something of the Steam community that the account has: its game, its number
/// among the items of that game, and its own number.
pub type OwnedItem = (AppId, u32, u64);

/// The items of these games that the account has.
pub(crate) async fn owned(conn: &Connection, apps: &[AppId]) -> Result<Vec<OwnedItem>, String> {
    let req = CQuestGetCommunityInventoryRequest { filter_appids: apps.to_vec() };
    let r: CQuestGetCommunityInventoryResponse = conn.call("Quest.GetCommunityInventory#1", &req).await.map_err(|e| e.to_string())?;
    Ok(r.items.iter().map(|i| (i.appid(), i.item_type(), i.communityitemid())).collect())
}

/// The games whose emoticons and backgrounds the account may buy.
pub(crate) async fn reward_apps(conn: &Connection) -> Result<Vec<AppId>, String> {
    let r: CLoyaltyRewardsGetEligibleAppsResponse = conn.call("LoyaltyRewards.GetEligibleApps#1", &CLoyaltyRewardsGetEligibleAppsRequest {}).await.map_err(|e| e.to_string())?;
    Ok(r.apps.iter().map(|a| a.appid()).collect())
}

/// An item of the Points Shop, or a bundle, as the user was asked about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub defid: u64,
    /// The price in the question. Steam refuses when it is another one by now.
    pub cost: u64,
    /// What the account has afterwards: games and numbers of items.
    pub gives: Vec<(AppId, u32)>,
}

impl Order {
    fn apps(&self) -> Vec<AppId> {
        let mut apps: Vec<AppId> = self.gives.iter().map(|g| g.0).collect();
        apps.sort_unstable();
        apps.dedup();
        apps
    }
}

/// Buy it, then look at what the account has, whatever the answer was.
pub(crate) async fn buy(conn: &Connection, order: &Order) -> (Result<(), Miss>, Result<Vec<OwnedItem>, String>) {
    let req = CLoyaltyRewardsRedeemPointsRequest { defid: Some(order.defid as u32), expected_points_cost: Some(order.cost as i64) };
    let answer = conn.call::<_, CLoyaltyRewardsRedeemPointsResponse>("LoyaltyRewards.RedeemPoints#1", &req).await.map(|_| ()).map_err(miss);
    let has = owned(conn, &order.apps()).await;
    (settled(answer, order, &has), has)
}

/// A lost answer, told by what the account has now.
fn settled(answer: Result<(), Miss>, order: &Order, has: &Result<Vec<OwnedItem>, String>) -> Result<(), Miss> {
    match (answer, has) {
        (Err(Miss::Unknown), Ok(items)) => {
            let there = |(app, item): &(AppId, u32)| items.iter().any(|i| (i.0, i.1) == (*app, *item));
            if !order.gives.is_empty() && order.gives.iter().all(there) { Ok(()) } else { Err(Miss::Nothing) }
        }
        (answer, _) => answer,
    }
}

/// The free item of a sale.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gift {
    /// One can be had now.
    pub ready: bool,
    /// When the next one can be had, Unix seconds (0: Steam names no time).
    pub next: u64,
    /// The one of today, once the account has it.
    pub item: Option<RewardItem>,
}

/// Whether a sale gives something away. An account without one gets an answer too.
pub(crate) async fn gift(conn: &Connection, language: &str) -> Result<Gift, String> {
    let req = CSaleItemRewardsCanClaimItemRequest { language: Some(language.into()) };
    let r: CSaleItemRewardsCanClaimItemResponse = conn.call("SaleItemRewards.CanClaimItem#1", &req).await.map_err(|e| e.to_string())?;
    Ok(Gift { ready: r.can_claim(), next: r.next_claim_time().into(), item: r.reward_item.map(reward) })
}

/// Take it. After a lost answer Steam says whether it was taken.
pub(crate) async fn take_gift(conn: &Connection, language: &str) -> Result<Gift, Miss> {
    let req = CSaleItemRewardsClaimItemRequest { language: Some(language.into()) };
    match conn.call::<_, CSaleItemRewardsClaimItemResponse>("SaleItemRewards.ClaimItem#1", &req).await.map_err(miss) {
        Ok(r) => Ok(Gift { ready: false, next: r.next_claim_time().into(), item: r.reward_item.map(reward) }),
        Err(Miss::Unknown) => match gift(conn, language).await {
            Ok(gift) if gift.ready => Err(Miss::Nothing),
            Ok(gift) => Ok(gift),
            Err(_) => Err(Miss::Unknown),
        },
        Err(e) => Err(e),
    }
}

fn reward(d: LoyaltyRewardDefinition) -> RewardItem {
    let (app_id, data) = (d.appid(), d.community_item_data.clone().unwrap_or_default());
    let small = store::points::picture(app_id, data.item_image_small());
    let large = store::points::picture(app_id, data.item_image_large());
    RewardItem {
        defid: d.defid().into(),
        app_id,
        class: d.community_item_class().max(0) as u32,
        item_type: d.community_item_type(),
        name: if data.item_title().is_empty() { data.item_name() } else { data.item_title() }.to_owned(),
        description: data.item_description().to_owned(),
        cost: d.point_cost().max(0) as u64,
        image: if large.is_empty() { small.clone() } else { large },
        small,
        animated: data.animated(),
        ..Default::default()
    }
}

/// Use an item that the account has: on the profile, or as the keyboard of Steam Deck.
pub(crate) async fn equip(conn: &Connection, item_class: u32, app: AppId, id: u64) -> Result<(), String> {
    let kind = match item_class {
        class::BACKGROUND => 0,
        class::MINI_BACKGROUND => 1,
        class::AVATAR_FRAME => 2,
        class::AVATAR => 3,
        class::KEYBOARD => {
            let req = proto::CPlayerSetSteamDeckKeyboardSkinRequest { communityitemid: Some(id) };
            return conn.call::<_, proto::CPlayerSetSteamDeckKeyboardSkinResponse>("Player.SetSteamDeckKeyboardSkin#1", &req).await.map(|_| ()).map_err(|e| e.to_string());
        }
        class::PROFILE => {
            let req = CQuestActivateProfileModifierItemRequest { appid: Some(app), communityitemid: Some(id), activate: Some(true) };
            return conn.call::<_, CQuestActivateProfileModifierItemResponse>("Quest.ActivateProfileModifierItem#1", &req).await.map(|_| ()).map_err(|e| e.to_string());
        }
        _ => return Err("This kind of item can't be equipped".into()),
    };
    crate::profile_edit::equip(conn, kind, id).await
}

/// Make the cards of a set into the next level of its badge, or into several.
pub(crate) async fn craft(web: &Web, app: AppId, foil: bool, craft: &model::Craft) -> Result<model::Crafted, Miss> {
    let me: SteamId = web.me;
    let sent = web
        .http
        .post(format!("{COMMUNITY}/profiles/{me}/ajaxcraftbadge/"))
        .header("Referer", format!("{COMMUNITY}/profiles/{me}/gamecards/{app}/"))
        .form(&craft_form(web, app, foil, craft))
        .send()
        .await;
    let answer = sent.map_err(|e| if e.is_connect() { Miss::Nothing } else { Miss::Unknown })?;
    // A server that gave up in the middle may have done it.
    if answer.status().is_server_error() {
        return Err(Miss::Unknown);
    }
    if !answer.status().is_success() {
        return Err(Miss::Refused(0));
    }
    crafted(&answer.json().await.map_err(|_| Miss::Unknown)?)
}

fn craft_form(web: &Web, app: AppId, foil: bool, craft: &model::Craft) -> [(&'static str, String); 5] {
    [("appid", app.to_string()), ("series", craft.series.to_string()), ("border_color", u32::from(foil).to_string()), ("levels", craft.levels.to_string()), ("sessionid", web.session_id.clone())]
}

/// The new badge and what came with it.
fn crafted(v: &Value) -> Result<model::Crafted, Miss> {
    let text = |v: &Value, key: &str| match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let number = |v: &Value, key: &str| v.get(key).and_then(|n| n.as_u64().or_else(|| n.as_str()?.parse().ok())).unwrap_or(0);
    let Some(badge) = v.get("Badge").filter(|b| b.is_object()) else {
        return Err(Miss::Refused(number(v, "success") as i32));
    };
    let mut out = model::Crafted { name: text(badge, "title"), icon: text(badge, "image"), game: text(badge, "game"), xp: text(badge, "xp"), time: number(badge, "unlocked_time"), ..Default::default() };
    for item in v.get("rgDroppedItems").and_then(|l| l.as_array()).into_iter().flatten() {
        if text(item, "type") == "levelup" {
            out.level = Some(number(item, "level") as u32);
        } else {
            out.gifts.push(model::CraftGift { label: text(item, "label"), title: text(item, "title"), about: text(item, "description"), image: text(item, "image"), rarity: number(item, "rarity") as u8 });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use net::{Packet, emsg};
    use proto::{CMsgProtoBufHeader, Message};
    use std::sync::{Arc, Mutex};

    /// Every request that came: its method and its body.
    type Asked = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// A Steam that gives these answers, a result and a body for each method. For
    /// any other its servers wait too long, which leaves open what has happened.
    fn steam(answers: Vec<(&'static str, i32, Vec<u8>)>) -> (Connection, Asked) {
        let (conn, mut sent) = Connection::loopback();
        conn.set_session(76561197960265729, 1);
        let asked = Asked::default();
        let (steam, log) = (conn.clone(), asked.clone());
        tokio::spawn(async move {
            while let Some(bytes) = sent.recv().await {
                let p = Packet::decode(&bytes).unwrap().unwrap();
                let method = p.header.target_job_name().to_owned();
                let (result, body) = answers.iter().find(|a| method.contains(a.0)).map_or((TIMED_OUT, vec![]), |a| (a.1, a.2.clone()));
                log.lock().unwrap().push((method, p.body));
                let header = CMsgProtoBufHeader { jobid_target: p.header.jobid_source, eresult: Some(result), ..Default::default() };
                steam.receive(Packet { emsg: emsg::SERVICE_METHOD_RESPONSE, header, body });
            }
        });
        (conn, asked)
    }

    fn inventory(items: &[(u32, u32, u64)]) -> Vec<u8> {
        let items = items.iter().map(|i| CQuestCommunityItem { appid: Some(i.0), item_type: Some(i.1), communityitemid: Some(i.2), ..Default::default() }).collect();
        CQuestGetCommunityInventoryResponse { items }.encode_to_vec()
    }

    fn count(asked: &Asked, method: &str) -> usize {
        asked.lock().unwrap().iter().filter(|a| a.0.contains(method)).count()
    }

    #[tokio::test]
    async fn a_game_is_given_up_with_one_request() {
        let (conn, asked) = steam(vec![("CancelLicense", 1, vec![])]);
        assert_eq!(give_up(&conn, 440).await, Ok(()));
        // Field 1, as Steam's interface writes it.
        assert_eq!(asked.lock().unwrap()[..], [("UserAccount.CancelLicenseForApp#1".to_owned(), vec![0x08, 0xb8, 0x03])]);
        let (conn, _) = steam(vec![("CancelLicense", 15, vec![])]);
        assert_eq!(give_up(&conn, 620).await, Err(Miss::Refused(15)), "bought");
        let (conn, asked) = steam(vec![]);
        assert_eq!(give_up(&conn, 440).await, Err(Miss::Unknown));
        assert_eq!(asked.lock().unwrap().len(), 1, "not sent again");
        assert_eq!(give_up(&Connection::closed(), 440).await, Err(Miss::Unknown));
    }

    #[tokio::test]
    async fn points_are_spent_once_also_when_the_answer_is_lost() {
        let order = Order { defid: 4118398, cost: 500, gives: vec![(2986370, 17)] };
        let has = |items: &[(u32, u32, u64)]| ("GetCommunityInventory", 1, inventory(items));
        let run = |answers| async {
            let (conn, asked) = steam(answers);
            let (result, _) = buy(&conn, &order).await;
            assert_eq!(count(&asked, "RedeemPoints"), 1);
            let body = asked.lock().unwrap()[0].1.clone();
            let sent = CLoyaltyRewardsRedeemPointsRequest::decode(&body[..]).unwrap();
            assert_eq!((sent.defid(), sent.expected_points_cost()), (4118398, 500));
            result
        };
        let mine = [(2986370, 17, 900)];
        assert_eq!(run(vec![("RedeemPoints", 1, vec![]), has(&mine)]).await, Ok(()));
        assert_eq!(run(vec![("RedeemPoints", 11, vec![]), has(&[])]).await, Err(Miss::Refused(11)), "another price");
        // No answer: the account has the item, has it not, or can't be asked.
        assert_eq!(run(vec![has(&mine)]).await, Ok(()));
        assert_eq!(run(vec![has(&[(2986370, 16, 1)])]).await, Err(Miss::Nothing));
        assert_eq!(run(vec![]).await, Err(Miss::Unknown));
        assert_eq!(run(vec![("RedeemPoints", TIMED_OUT, vec![])]).await, Err(Miss::Unknown));
    }

    #[tokio::test]
    async fn the_free_item_of_a_sale_is_taken_once() {
        let sticker = LoyaltyRewardDefinition {
            appid: Some(1880140),
            defid: Some(5),
            community_item_class: Some(class::STICKER as i32),
            community_item_type: Some(9),
            community_item_data: Some(LoyaltyRewardDefinitionCommunityItemData { item_title: Some("Owl".into()), item_image_small: Some("s.png".into()), ..Default::default() }),
            ..Default::default()
        };
        let can = |ready| CSaleItemRewardsCanClaimItemResponse { can_claim: Some(ready), next_claim_time: Some(77), reward_item: (!ready).then(|| sticker.clone()) }.encode_to_vec();
        let claimed = CSaleItemRewardsClaimItemResponse { communityitemid: Some(3), next_claim_time: Some(77), reward_item: Some(sticker.clone()) }.encode_to_vec();
        let (conn, _) = steam(vec![("ClaimItem", 1, claimed)]);
        let got = take_gift(&conn, "french").await.unwrap();
        let item = got.item.unwrap();
        assert_eq!((got.ready, got.next, item.name.as_str(), item.item_type), (false, 77, "Owl", 9));
        assert!(item.image.ends_with("/1880140/s.png"));
        for (ready, wanted) in [(true, Some(Miss::Nothing)), (false, None)] {
            let (conn, asked) = steam(vec![("CanClaimItem", 1, can(ready))]);
            assert_eq!(take_gift(&conn, "french").await.err(), wanted);
            assert_eq!(count(&asked, ".ClaimItem"), 1);
        }
        assert!(gift(&steam(vec![("CanClaimItem", 1, vec![])]).0, "french").await.is_ok_and(|g| g == Gift::default()), "no sale");
    }

    #[test]
    fn a_crafted_badge_and_its_gifts_are_read() {
        let v = serde_json::json!({ "Badge": { "title": "Farmhand", "image": "https://x/b.png", "game": "Stardew Valley Badge", "xp": 300, "unlocked_time": "1700000000" }, "rgDroppedItems": [
            { "type": "levelup", "level": 28, "level_css_class": "friendPlayerLevel lvl_20" },
            { "title": ":junimo:", "description": "Stardew Valley Emoticon", "image": "https://x/e.png", "label": "Emoticon", "rarity": 2 },
        ] });
        let got = crafted(&v).unwrap();
        assert_eq!((got.name.as_str(), got.xp.as_str(), got.time, got.level), ("Farmhand", "300", 1_700_000_000, Some(28)));
        assert_eq!((got.gifts.len(), got.gifts[0].title.as_str(), got.gifts[0].rarity), (1, ":junimo:", 2));
        assert_eq!(crafted(&serde_json::json!({ "success": 8 })).unwrap_err(), Miss::Refused(8));
        assert_eq!(crafted(&serde_json::json!([])).unwrap_err(), Miss::Refused(0));
    }

    #[test]
    fn a_craft_names_the_set_as_steams_page_does() {
        let form = craft_form(&Web { session_id: "s".into(), ..Web::anonymous() }, 413150, true, &model::Craft { series: 1, levels: 2, ..Default::default() });
        assert_eq!(form.map(|f| format!("{}={}", f.0, f.1)), ["appid=413150", "series=1", "border_color=1", "levels=2", "sessionid=s"]);
    }
}
