//! Library collections kept in step with Steam.
//!
//! Steam stores them in the CloudConfigStore, namespace 1, one entry per
//! collection: key `user-collections.<id>`, value JSON
//! `{"id":…,"name":…,"added":[app ids],"removed":[…]}`. Favorites and
//! Hidden are the entries `favorite` and `hidden`; collections the player
//! made are `uc-<random>`. A dynamic collection has a `filterSpec` as well:
//! it holds every game that passes this filter, those that were `added` by
//! hand, and none that were `removed`. The filter goes through here as the
//! JSON it is, so what this version does not know in it is written back.
//!
//! The library keeps the state it last agreed on with Steam (the "base").
//! At sign-in it merges base, this PC and Steam three ways, so changes made
//! on either side since then both survive; after that, anything this PC
//! changes is uploaded, merged with what Steam has by then.

use model::AppId;
use net::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The Steam namespace that holds library collections.
const NAMESPACE: u32 = 1;
const PREFIX: &str = "user-collections.";

/// One collection's contents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Empty for Favorites and Hidden, which have Steam's own names.
    pub name: String,
    /// The games the player put in.
    pub games: BTreeSet<AppId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic: Option<Dynamic>,
}

/// What a collection that a filter fills has in addition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dynamic {
    /// The `filterSpec` as Steam has it.
    pub filter: Value,
    /// Games the player took out, whatever the filter says.
    pub removed: BTreeSet<AppId>,
}

/// Collections by Steam id ("favorite", "hidden", "uc-…").
pub type Collections = BTreeMap<String, Entry>;

/// A new id for a collection made here, in Steam's own form.
pub fn new_id() -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    // splitmix64 over the time and a counter: unique enough for ids that
    // only have to differ within one account.
    let mut x = nanos ^ COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (std::process::id() as u64) << 32;
    let mut id = String::from("uc-");
    for _ in 0..12 {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        id.push(ALPHABET[(z % ALPHABET.len() as u64) as usize] as char);
    }
    id
}

fn app_id(v: &Value) -> Option<AppId> {
    v.as_u64().and_then(|n| AppId::try_from(n).ok())
}

/// The collections among the entries of the namespace, given as (key, value).
pub fn read<'a>(entries: impl Iterator<Item = (&'a str, &'a str)>) -> Collections {
    entries.filter_map(|(key, value)| Some((key.strip_prefix(PREFIX)?.to_string(), entry(key, value)?))).collect()
}

fn entry(key: &str, value: &str) -> Option<Entry> {
    let v: Value = serde_json::from_str(value).ok()?;
    v.get("id")?.as_str()?;
    let ids = |key: &str| -> BTreeSet<AppId> { v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(app_id).collect() };
    let (mut games, removed) = (ids("added"), ids("removed"));
    let dynamic = v.get("filterSpec").filter(|f| f.is_object()).map(|f| Dynamic { filter: f.clone(), removed: removed.clone() });
    if dynamic.is_none() {
        games.retain(|id| !removed.contains(id));
    }
    let system = matches!(key.strip_prefix(PREFIX), Some("favorite" | "hidden"));
    let name = v.get("name").and_then(Value::as_str).filter(|_| !system).unwrap_or_default().to_string();
    Some(Entry { name, games, dynamic })
}

/// Three-way merge of collections: `base` is what this PC and Steam last
/// agreed on. Games added or removed on either side since then are kept;
/// a collection deleted on one side and untouched on the other goes; one
/// new on both sides (no base) gets the games of both.
pub fn merge(base: &Collections, local: &Collections, remote: &Collections) -> Collections {
    let ids: BTreeSet<&String> = base.keys().chain(local.keys()).chain(remote.keys()).collect();
    ids.into_iter().filter_map(|id| Some((id.clone(), merge_one(base.get(id), local.get(id), remote.get(id))?))).collect()
}

fn merge_one(b: Option<&Entry>, l: Option<&Entry>, r: Option<&Entry>) -> Option<Entry> {
    match (b, l, r) {
        (_, None, None) => None,
        // New on one side.
        (None, Some(x), None) | (None, None, Some(x)) => Some(x.clone()),
        // Deleted on one side: gone, unless the other side changed it.
        (Some(b), Some(x), None) | (Some(b), None, Some(x)) => (x != b).then(|| x.clone()),
        (None, Some(l), Some(r)) => Some(Entry {
            name: if l.name.is_empty() { r.name.clone() } else { l.name.clone() },
            games: l.games.union(&r.games).copied().collect(),
            dynamic: r.dynamic.clone().or_else(|| l.dynamic.clone()),
        }),
        (Some(b), Some(l), Some(r)) => Some(Entry {
            name: if l.name != b.name { l.name.clone() } else { r.name.clone() },
            games: joined(&b.games, &l.games, &r.games),
            dynamic: match (&b.dynamic, &l.dynamic, &r.dynamic) {
                (b, l, r) if l == b => r.clone(),
                (Some(b), Some(l), Some(r)) => Some(Dynamic {
                    filter: if l.filter != b.filter { l.filter.clone() } else { r.filter.clone() },
                    removed: joined(&b.removed, &l.removed, &r.removed),
                }),
                (_, l, _) => l.clone(),
            },
        }),
    }
}

/// `base` with what either side added, and without what either side took out.
fn joined(base: &BTreeSet<AppId>, l: &BTreeSet<AppId>, r: &BTreeSet<AppId>) -> BTreeSet<AppId> {
    let mut games = base.clone();
    for side in [l, r] {
        games.extend(side.difference(base));
    }
    for side in [l, r] {
        for gone in base.difference(side) {
            games.remove(gone);
        }
    }
    games
}

/// A collection to write to Steam: what both sides last agreed on, and what
/// it is here now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    pub base: Option<Entry>,
    pub now: Entry,
}

/// What to send so Steam matches `local`: (changed or new, deleted ids).
pub fn diff(base: &Collections, local: &Collections) -> (Vec<Change>, Vec<String>) {
    let change = |(id, now): (&String, &Entry)| Change { id: id.clone(), base: base.get(id).cloned(), now: now.clone() };
    let save = local.iter().filter(|(id, e)| base.get(*id) != Some(e)).map(change).collect();
    // Favorites and Hidden always exist in Steam; never delete them.
    let delete = base.keys().filter(|id| !local.contains_key(*id) && !matches!(id.as_str(), "favorite" | "hidden")).cloned().collect();
    (save, delete)
}

/// The JSON Steam stores for a collection, keeping any fields Steam put in
/// the old value that we don't know about.
pub fn value(old: Option<&str>, id: &str, e: &Entry) -> String {
    let mut map: Map<String, Value> = old.and_then(|o| serde_json::from_str::<Value>(o).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    map.entry("id").or_insert_with(|| Value::from(id));
    // Favorites and Hidden have Steam's own names; keep them.
    if !e.name.is_empty() || !map.contains_key("name") {
        map.insert("name".into(), Value::from(e.name.clone()));
    }
    let none = BTreeSet::new();
    let removed = e.dynamic.as_ref().map_or(&none, |d| &d.removed);
    for (key, ids) in [("added", &e.games), ("removed", removed)] {
        let ids = list(map.get(key), ids);
        map.insert(key.into(), ids);
    }
    match &e.dynamic {
        Some(d) => map.insert("filterSpec".into(), d.filter.clone()),
        None => map.remove("filterSpec"),
    };
    Value::Object(map).to_string()
}

/// `ids` in the order they have in `old`, with what is no game number there.
fn list(old: Option<&Value>, ids: &BTreeSet<AppId>) -> Value {
    let mut list = old.and_then(Value::as_array).cloned().unwrap_or_default();
    let had: BTreeSet<AppId> = list.iter().filter_map(app_id).collect();
    list.retain(|v| app_id(v).is_none_or(|id| ids.contains(&id)));
    list.extend(ids.difference(&had).map(|id| Value::from(*id)));
    Value::Array(list)
}

async fn download(conn: &Connection) -> Result<proto::webui::CCloudConfigStoreDownloadResponse, String> {
    use proto::webui::*;
    let req = CCloudConfigStoreDownloadRequest { versions: vec![CCloudConfigStoreNamespaceVersion { enamespace: Some(NAMESPACE), version: Some(0) }] };
    conn.call("CloudConfigStore.Download#1", &req).await.map_err(|e| e.to_string())
}

/// The collections as Steam has them now.
pub async fn load(conn: &Connection) -> Result<Collections, String> {
    let all = download(conn).await?;
    Ok(read(all.data.iter().flat_map(|d| &d.entries).filter(|e| !e.is_deleted()).map(|e| (e.key(), e.value()))))
}

/// Write collections to Steam: `save` are created or replaced, `delete`
/// removed. Reads the namespace first: each entry goes up with the version
/// Steam expects, and with what the official client changed in it meanwhile.
pub async fn save(conn: &Connection, save: &[Change], delete: &[String]) -> Result<(), String> {
    use proto::webui::*;
    let current = download(conn).await?;
    let data = current.data.iter().find(|d| d.enamespace() == NAMESPACE);
    let known: BTreeMap<&str, &CCloudConfigStoreEntry> = data.map(|d| d.entries.iter().map(|e| (e.key(), e)).collect()).unwrap_or_default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
    let mut entries = Vec::new();
    for change in save {
        let key = format!("{PREFIX}{}", change.id);
        let old = known.get(key.as_str());
        let there = old.filter(|o| !o.is_deleted()).map(|o| o.value());
        entries.push(CCloudConfigStoreEntry {
            value: Some(changed(there, change)),
            key: Some(key),
            is_deleted: Some(false),
            timestamp: Some(now),
            version: old.and_then(|o| o.version),
        });
    }
    for id in delete {
        let key = format!("{PREFIX}{id}");
        let Some(old) = known.get(key.as_str()) else { continue };
        entries.push(CCloudConfigStoreEntry { key: Some(key), is_deleted: Some(true), value: None, timestamp: Some(now), version: old.version });
    }
    if entries.is_empty() {
        return Ok(());
    }
    let req = CCloudConfigStoreUploadRequest { data: vec![CCloudConfigStoreNamespaceData { enamespace: Some(NAMESPACE), version: data.and_then(|d| d.version), entries, horizon: None }] };
    conn.call::<_, CCloudConfigStoreUploadResponse>("CloudConfigStore.Upload#1", &req).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// The new value of an entry that is `there`. What was merged in from Steam
/// shows here after the next sign-in.
fn changed(there: Option<&str>, change: &Change) -> String {
    let key = format!("{PREFIX}{}", change.id);
    let theirs = there.and_then(|v| entry(&key, v));
    let merged = merge_one(change.base.as_ref(), Some(&change.now), theirs.as_ref());
    value(there, &change.id, merged.as_ref().unwrap_or(&change.now))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, games: &[AppId]) -> Entry {
        Entry { name: name.into(), games: games.iter().copied().collect(), dynamic: None }
    }
    fn map(items: &[(&str, Entry)]) -> Collections {
        items.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn merges_changes_from_both_sides() {
        let base = map(&[("favorite", e("", &[1, 2])), ("uc-a", e("A", &[10])), ("uc-gone-here", e("G", &[5])), ("uc-gone-there", e("T", &[6]))]);
        let local = map(&[("favorite", e("", &[1, 2, 3])), ("uc-a", e("A2", &[10])), ("uc-gone-there", e("T", &[6])), ("uc-new-here", e("N", &[7]))]);
        let remote = map(&[("favorite", e("", &[2, 4])), ("uc-a", e("A", &[10, 11])), ("uc-gone-here", e("G", &[5])), ("uc-new-there", e("M", &[8]))]);
        let m = merge(&base, &local, &remote);
        // 3 added here, 4 added there, 1 removed there.
        assert_eq!(m["favorite"], e("", &[2, 3, 4]));
        // Renamed here, game added there.
        assert_eq!(m["uc-a"], e("A2", &[10, 11]));
        assert!(!m.contains_key("uc-gone-here"));
        assert!(!m.contains_key("uc-gone-there"));
        assert_eq!(m["uc-new-here"], e("N", &[7]));
        assert_eq!(m["uc-new-there"], e("M", &[8]));
    }

    #[test]
    fn first_sync_unites_both_sides() {
        let local = map(&[("favorite", e("", &[1]))]);
        let remote = map(&[("favorite", e("Favorites", &[2]))]);
        assert_eq!(merge(&Collections::new(), &local, &remote)["favorite"], e("Favorites", &[1, 2]));
    }

    #[test]
    fn diff_finds_changes_and_deletes_but_keeps_favorites() {
        let base = map(&[("favorite", e("", &[1])), ("hidden", e("", &[])), ("uc-a", e("A", &[1])), ("uc-b", e("B", &[2]))]);
        let local = map(&[("favorite", e("", &[1, 2])), ("uc-a", e("A", &[1]))]);
        let (save, delete) = diff(&base, &local);
        assert_eq!(save, vec![Change { id: "favorite".into(), base: Some(e("", &[1])), now: e("", &[1, 2]) }]);
        assert_eq!(delete, vec!["uc-b".to_string()]);
    }

    #[test]
    fn value_keeps_unknown_fields_and_steam_names() {
        let v = value(Some(r#"{"id":"favorite","name":"Favorites","added":[1],"removed":[2],"extra":true}"#), "favorite", &e("", &[3, 1]));
        let v: Value = serde_json::from_str(&v).unwrap();
        assert_eq!(v["name"], "Favorites");
        assert_eq!(v["added"], serde_json::json!([1, 3]));
        assert_eq!(v["removed"], serde_json::json!([]));
        assert_eq!(v["extra"], true);
    }

    /// As Steam writes one, with fields, a group and options of a later version.
    const DYNAMIC: &str = r#"{"id":"uc-dyn","name":"Short ones","added":[620,17,400,"later"],"removed":[570,10],"color":{"r":1.5},"filterSpec":{
        "nFormatVersion":2,"strSearchText":"","later":[1,{"a":null}],"setSuggestions":{},"filterGroups":[
        {"rgOptions":[],"bAcceptUnion":true},{"rgOptions":[4],"bAcceptUnion":false},{"rgOptions":[7,99,"x"],"bAcceptUnion":false,"weight":2},
        {"rgOptions":[],"bAcceptUnion":false},{"rgOptions":[19,492],"bAcceptUnion":true},{"rgOptions":[],"bAcceptUnion":false},
        {"rgOptions":[],"bAcceptUnion":false},{"rgOptions":[],"bAcceptUnion":false},{"rgOptions":[],"bAcceptUnion":false},{"rgOptions":[3]}]}}"#;

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_dynamic_collection_is_written_back_as_it_was_read() {
        let read = read([("user-collections.uc-dyn", DYNAMIC), ("showcases.1", "{}")].into_iter());
        let entry = &read["uc-dyn"];
        assert_eq!((entry.name.as_str(), entry.games.len(), read.len()), ("Short ones", 3, 1));
        assert_eq!(entry.dynamic.as_ref().unwrap().removed, [10, 570].into());
        // Also after it was kept in the settings of the library.
        let kept: Entry = serde_json::from_str(&serde_json::to_string(entry).unwrap()).unwrap();
        assert_eq!(json(&value(Some(DYNAMIC), "uc-dyn", &kept)), json(DYNAMIC));

        // A new name and one more game change nothing else.
        let mut now = kept.clone();
        now.name = "Short".into();
        now.games.insert(730);
        let mut wanted = json(DYNAMIC);
        wanted["name"] = "Short".into();
        wanted["added"].as_array_mut().unwrap().push(730.into());
        assert_eq!(json(&changed(Some(DYNAMIC), &Change { id: "uc-dyn".into(), base: Some(kept), now })), wanted);
    }

    #[test]
    fn a_filter_changed_in_steam_meanwhile_is_not_overwritten() {
        let base = read([("user-collections.uc-dyn", DYNAMIC)].into_iter()).remove("uc-dyn").unwrap();
        let there = DYNAMIC.replace("[19,492]", "[19]").replace("[570,10]", "[570]");
        let mut now = base.clone();
        now.games.remove(&17);
        let written = json(&changed(Some(&there), &Change { id: "uc-dyn".into(), base: Some(base.clone()), now: now.clone() }));
        assert_eq!(written["filterSpec"], json(&there)["filterSpec"]);
        assert_eq!((&written["added"], &written["removed"]), (&serde_json::json!([620, 400, "later"]), &serde_json::json!([570])));

        // A simple collection that Steam has turned into a dynamic one keeps the filter.
        let simple = Entry { dynamic: None, ..base.clone() };
        let more = Entry { name: "Other".into(), ..simple.clone() };
        let written = json(&changed(Some(DYNAMIC), &Change { id: "uc-dyn".into(), base: Some(simple.clone()), now: more }));
        assert_eq!((&written["filterSpec"], &written["name"]), (&json(DYNAMIC)["filterSpec"], &"Other".into()));

        // One that was frozen here is simple from now on.
        let written = json(&changed(Some(DYNAMIC), &Change { id: "uc-dyn".into(), base: Some(base), now: simple }));
        assert!(written.get("filterSpec").is_none());
        assert_eq!(written["removed"], serde_json::json!([]));
    }

    #[test]
    fn reads_what_steam_shows() {
        let entries = [
            ("user-collections.favorite", r#"{"id":"favorite","name":"Favorites","added":[570,620,730],"removed":[730]}"#),
            ("user-collections.uc-1", "no json"),
            ("showcases.1", "{}"),
        ];
        assert_eq!(read(entries.into_iter()), map(&[("favorite", e("", &[570, 620]))]));
    }

    #[test]
    fn ids_look_like_steams() {
        let (a, b) = (new_id(), new_id());
        assert!(a.starts_with("uc-") && a.len() == 15);
        assert_ne!(a, b);
    }
}
