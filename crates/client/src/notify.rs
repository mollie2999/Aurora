//! Steam notifications (the bell). Each one carries a small JSON blob whose
//! fields depend on its type, so details are picked out by common names.

use serde_json::Value;

pub fn convert(n: &proto::webui::SteamNotificationData) -> model::Notification {
    let data = n.body_data().to_string();
    tracing::debug!("notification type {} data {}", n.notification_type(), data);
    let v: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
    model::Notification {
        id: n.notification_id(),
        kind: n.notification_type(),
        time: n.timestamp() as u64,
        read: n.read(),
        targets: n.notification_targets(),
        app_id: find_num(&v, &["appid", "app_id"]).map(|a| a as model::AppId),
        from: find_num(&v, &FROM).map(to_steamid),
        text: find_str(&v, &["title", "text", "item_name", "name", "game_name", "subject"]),
        context_id: find_num(&v, &["context_id", "contextid"]),
        asset_id: find_num(&v, &["asset_id", "assetid"]),
        source_app: find_num(&v, &["source_appid"]).map(|a| a as model::AppId),
        ticket: find_str(&v, &["ticket"]),
        data,
    }
}

/// The names under which the types give a person: who asks, sends or answers.
/// For a comment it is the owner of what was commented on.
const FROM: [&str; 13] = [
    "steamid", "steam_id", "requestor_id", "sender", "steamid_sender", "owner_steam_id", "gifter_account", "inviter", "requestor_steamid", "responder_steamid",
    "steamid_approver", "accountid", "account_id",
];

/// Account ids (32-bit) become full SteamIDs.
fn to_steamid(id: u64) -> u64 {
    if id < (1 << 32) { id + 76561197960265728 } else { id }
}

fn find_num(v: &Value, keys: &[&str]) -> Option<u64> {
    keys.iter().find_map(|k| {
        let x = v.get(*k)?;
        x.as_u64().or_else(|| x.as_str()?.parse().ok())
    })
    .filter(|n| *n != 0)
}

fn find_str(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| v.get(*k)?.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_names_who_it_is_from() {
        let from = |kind: i32, data: &str| {
            let n = proto::webui::SteamNotificationData { notification_type: Some(kind), body_data: Some(data.into()), ..Default::default() };
            convert(&n).from
        };
        let friend = Some(76561197960265728 + 101);
        assert_eq!(from(2, r#"{"gifter_account":101}"#), friend);
        assert_eq!(from(5, r#"{"requestor_id":"101","state":1}"#), friend);
        assert_eq!(from(16, r#"{"inviter":"76561197960265829","familyid":"7"}"#), friend);
        assert_eq!(from(17, r#"{"requestor_steamid":"76561197960265829","familyid":"7","request_id":"3"}"#), friend);
        assert_eq!(from(21, r#"{"steamid_approver":"76561197960265829","approved":true}"#), friend);
        // The owner of the page, not the one who wrote.
        assert_eq!(from(3, r#"{"owner_steam_id":"76561197960265829","account_id":7}"#), friend);
        assert_eq!(from(6, r#"{"title":"Sale"}"#), None);
    }
}
