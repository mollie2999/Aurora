//! ISteamUGC: the Workshop for games. Queries, subscriptions, votes,
//! favorites, downloads and publishing/updating go to Steam's PublishedFile
//! service through Aurora; items download into
//! `steamapps/workshop/content/<app>/<item>` like Steam's client puts them,
//! and subscribed items that aren't there yet download when the game first
//! asks for its subscriptions.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use crate::ifaces::{This, copy_out, put, slice, text};
use crate::protocol::{Reply, Request, UgcItem, UgcQuery, UgcSubscription, UgcUpdate};
use crate::state::{Bytes, lock};
use crate::vt::Fp;
use std::collections::{HashMap, HashSet};
use std::ffi::c_char;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};

const QUERY_COMPLETED: i32 = 3401;
const REQUEST_DETAILS_RESULT: i32 = 3402;
const CREATE_ITEM_RESULT: i32 = 3403;
const SUBMIT_ITEM_UPDATE_RESULT: i32 = 3404;
const ITEM_INSTALLED: i32 = 3405;
const DOWNLOAD_ITEM_RESULT: i32 = 3406;
const FAVORITES_CHANGED: i32 = 3407;
const SET_VOTE_RESULT: i32 = 3408;
const GET_VOTE_RESULT: i32 = 3409;
const START_PLAYTIME_RESULT: i32 = 3410;
const STOP_PLAYTIME_RESULT: i32 = 3411;
const DELETE_ITEM_RESULT: i32 = 3417;
const SUBSCRIPTIONS_CHANGED: i32 = 3418;
const SUBSCRIBE_RESULT: i32 = 1313;
const UNSUBSCRIBE_RESULT: i32 = 1315;
const FILE_SUBSCRIBED: i32 = 1321;
const FILE_UNSUBSCRIBED: i32 = 1322;

const INVALID: u64 = u64::MAX;
const OK: i32 = 1;
const FAIL: i32 = 2;

/// SteamUGCDetails_t up to m_unNumChildren: the part every SDK version has
/// (newer ones append m_ulTotalFilesSize, which old games have no room for).
const DETAILS: usize = 9772;
const DETAILS_PADDED: usize = 9776;

pub fn imp(name: &str) -> Option<Fp> {
    macro_rules! f {
        ($f:expr) => {
            Some($f as Fp)
        };
    }
    match name {
        "CreateQueryUserUGCRequest" => f!(create_user),
        "CreateQueryAllUGCRequestPage" | "CreateQueryAllUGCRequest" => f!(create_all_page),
        "CreateQueryAllUGCRequestCursor" => f!(create_all_cursor),
        "CreateQueryUGCDetailsRequest" => f!(create_details),
        "SendQueryUGCRequest" => f!(send_query),
        "GetQueryUGCResult" => f!(result),
        "GetQueryUGCNumTags" => f!(num_tags),
        "GetQueryUGCTag" => f!(tag),
        "GetQueryUGCTagDisplayName" => f!(tag_display),
        "GetQueryUGCPreviewURL" => f!(preview_url),
        "GetQueryUGCMetadata" => f!(metadata),
        "GetQueryUGCChildren" => f!(children),
        "GetQueryUGCStatistic" => f!(statistic),
        "GetQueryUGCNumAdditionalPreviews" => f!(num_previews),
        "GetQueryUGCAdditionalPreview" => f!(preview),
        "GetQueryUGCNumKeyValueTags" => f!(num_kv),
        "GetQueryUGCKeyValueTag" => f!(kv),
        "GetQueryFirstUGCKeyValueTag" => f!(first_kv),
        "ReleaseQueryUGCRequest" => f!(release),
        "AddRequiredTag" => f!(add_required_tag),
        "AddRequiredTagGroup" => f!(add_tag_group),
        "AddExcludedTag" => f!(add_excluded_tag),
        "SetReturnOnlyIDs" => f!(only_ids),
        "SetReturnKeyValueTags" => f!(return_kv),
        "SetReturnLongDescription" => f!(long_description),
        "SetReturnMetadata" => f!(return_metadata),
        "SetReturnChildren" => f!(return_children),
        "SetReturnAdditionalPreviews" => f!(return_previews),
        "SetReturnTotalOnly" => f!(total_only),
        "SetReturnPlaytimeStats" => f!(playtime_days),
        "SetLanguage" => f!(language),
        "SetAllowCachedResponse" => f!(max_age),
        "SetCloudFileNameFilter" => f!(cloud_filename),
        "SetMatchAnyTag" => f!(match_any),
        "SetSearchText" => f!(search),
        "SetRankedByTrendDays" => f!(trend_days),
        "SetTimeCreatedDateRange" => f!(created_range),
        "SetTimeUpdatedDateRange" => f!(updated_range),
        "AddRequiredKeyValueTag" => f!(add_kv),
        "SetAdminQuery" => f!(yes),
        "RequestUGCDetails" => f!(request_details),
        "CreateItem" => f!(create_item),
        "StartItemUpdate" => f!(start_update),
        "SetItemTitle" => f!(set_item_title),
        "SetItemDescription" => f!(set_item_description),
        "SetItemUpdateLanguage" => f!(set_item_language),
        "SetItemMetadata" => f!(set_item_metadata),
        "SetItemVisibility" => f!(set_item_visibility),
        "SetItemTags" => f!(set_item_tags),
        "SetItemContent" => f!(set_item_content),
        "SetItemPreview" => f!(set_item_preview),
        "RemoveAllItemKeyValueTags" => f!(remove_all_item_kv),
        "RemoveItemKeyValueTags" => f!(remove_item_kv),
        "AddItemKeyValueTag" => f!(add_item_kv),
        "SubmitItemUpdate" => f!(submit_update),
        "GetItemUpdateProgress" => f!(update_progress),
        "DeleteItem" => f!(delete_item),
        "SetUserItemVote" => f!(set_vote),
        "GetUserItemVote" => f!(get_vote),
        "AddItemToFavorites" => f!(favorite_add),
        "RemoveItemFromFavorites" => f!(favorite_remove),
        "SubscribeItem" => f!(subscribe),
        "UnsubscribeItem" => f!(unsubscribe),
        "GetNumSubscribedItems" => f!(count),
        "GetSubscribedItems" => f!(items),
        "GetNumSubscribedItems021" => f!(count_all),
        "GetSubscribedItems021" => f!(items_all),
        "SetItemsDisabledLocally" => f!(set_disabled),
        "SetSubscriptionsLoadOrder" => f!(set_load_order),
        "GetItemState" => f!(state),
        "GetItemInstallInfo" => f!(install_info),
        "GetItemDownloadInfo" => f!(download_info),
        "DownloadItem" => f!(download),
        "BInitWorkshopForGameServer" => f!(yes),
        "StartPlaytimeTracking" => f!(start_playtime),
        "StopPlaytimeTracking" | "StopPlaytimeTrackingForAllItems" => f!(stop_playtime),
        _ => None,
    }
}

#[derive(Default)]
struct UpdateState {
    update: UgcUpdate,
    /// EItemUpdateStatus: 0 Invalid, 1 PreparingConfig, 2 PreparingContent,
    /// 3 UploadingContent, 4 UploadingPreviewFile, 5 CommittingChanges.
    status: i32,
    processed: u64,
    total: u64,
}

#[derive(Default)]
struct Ugc {
    next: u64,
    queries: HashMap<u64, (UgcQuery, Vec<UgcItem>)>,
    updates: HashMap<u64, UpdateState>,
    subscribed: Option<Vec<UgcSubscription>>,
    /// Downloading now: item -> expected bytes.
    downloading: HashMap<u64, u64>,
    queued: HashSet<u64>,
}

static U: LazyLock<Mutex<Ugc>> = LazyLock::new(|| Mutex::new(Ugc { next: 1, ..Default::default() }));

/// Lock order: this first, then the global state.
fn u() -> MutexGuard<'static, Ugc> {
    U.lock().unwrap_or_else(|e| e.into_inner())
}

extern "C" fn yes() -> bool {
    true
}

fn app_id() -> u32 {
    lock().session.as_ref().map(|s| s.app_id).unwrap_or(0)
}

// --------------------------------------------------------------- queries

fn new_query(q: UgcQuery) -> u64 {
    let mut u = u();
    let h = u.next;
    u.next += 1;
    let language = lock().session.as_ref().map(|s| s.game_language.clone()).unwrap_or_default();
    u.queries.insert(h, (UgcQuery { language, ..q }, Vec::new()));
    h
}

/// Change a query that hasn't been sent; false for a bad handle.
fn with_query(h: u64, f: impl FnOnce(&mut UgcQuery)) -> bool {
    match u().queries.get_mut(&h) {
        Some((q, _)) => {
            f(q);
            true
        }
        None => false,
    }
}

extern "C" fn create_user(_t: This, account: u32, list: i32, matching: i32, sort: i32, creator: u32, consumer: u32, page: u32) -> u64 {
    new_query(UgcQuery { kind: 0, account, list, matching, sort, creator_app: creator, consumer_app: consumer, page, ..Default::default() })
}

extern "C" fn create_all_page(_t: This, query: i32, matching: i32, creator: u32, consumer: u32, page: u32) -> u64 {
    new_query(UgcQuery { kind: 1, query, matching, creator_app: creator, consumer_app: consumer, page, ..Default::default() })
}

extern "C" fn create_all_cursor(_t: This, query: i32, matching: i32, creator: u32, consumer: u32, cursor: *const c_char) -> u64 {
    let c = unsafe { text(cursor) };
    // "*" (or empty) means the first page.
    let cursor = Some(if c.is_empty() { "*".to_string() } else { c });
    new_query(UgcQuery { kind: 1, query, matching, creator_app: creator, consumer_app: consumer, page: 1, cursor, ..Default::default() })
}

extern "C" fn create_details(_t: This, ids: *const u64, n: u32) -> u64 {
    if ids.is_null() || n == 0 {
        return INVALID;
    }
    let ids = (0..n as usize).map(|i| unsafe { ids.add(i).read_unaligned() }).collect();
    new_query(UgcQuery { kind: 2, ids, ..Default::default() })
}

/// SteamUGCQueryCompleted_t: handle, EResult, returned, total, cached, next cursor.
fn query_completed(h: u64, eresult: i32, returned: u32, total: u32, cursor: &str) -> Vec<u8> {
    let mut b = Bytes::new(280);
    b.u64(0, h).i32(8, eresult).u32(12, returned).u32(16, total).str(21, 256, cursor);
    b.0
}

extern "C" fn send_query(_t: This, h: u64) -> u64 {
    let Some(q) = u().queries.get(&h).map(|(q, _)| q.clone()) else { return 0 };
    let call = lock().new_call();
    std::thread::spawn(move || {
        let (eresult, total, items, cursor) = match crate::ipc::request(Request::UgcQuery(Box::new(q))) {
            Some(Reply::UgcResults { eresult, total, items, cursor }) => (eresult, total, items, cursor),
            _ => (FAIL, 0, Vec::new(), String::new()),
        };
        let n = items.len() as u32;
        if let Some(e) = u().queries.get_mut(&h) {
            e.1 = items;
        }
        crate::log!("ugc: query {h}: result {eresult}, {n} of {total}");
        lock().complete(call, QUERY_COMPLETED, query_completed(h, eresult, n, total, &cursor), eresult != OK);
    });
    call
}

/// A result of a finished query.
fn item_of(h: u64, i: u32) -> Option<UgcItem> {
    u().queries.get(&h)?.1.get(i as usize).cloned()
}

/// SteamUGCDetails_t (Windows packing).
fn details(it: &UgcItem) -> Vec<u8> {
    let mut b = Bytes::new(DETAILS_PADDED);
    let tags: Vec<&str> = it.tags.iter().map(|(t, _)| t.as_str()).collect();
    b.u64(0, it.id).i32(8, it.result).i32(12, it.file_type).u32(16, it.creator_app).u32(20, it.consumer_app);
    b.str(24, 129, &it.title).str(153, 8000, &it.description);
    b.u64(8160, it.owner).u32(8168, it.created).u32(8172, it.updated).u32(8176, it.created).i32(8180, it.visibility);
    b.u8(8184, it.banned as u8).u8(8185, it.accepted as u8).u8(8186, (tags.join(",").len() > 1024) as u8).str(8187, 1025, &tags.join(","));
    b.u64(9216, it.file).u64(9224, it.preview_file).str(9232, 260, &it.file_name);
    b.i32(9492, it.file_size.min(i32::MAX as u64) as i32).i32(9496, it.preview_size.min(i32::MAX as u64) as i32).str(9500, 256, &it.url);
    b.u32(9756, it.votes_up).u32(9760, it.votes_down).u32(9764, it.score.to_bits()).u32(9768, it.children.len() as u32);
    b.0
}

fn write(out: *mut u8, data: &[u8]) {
    if !out.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), out, data.len()) };
    }
}

extern "C" fn result(_t: This, h: u64, i: u32, out: *mut u8) -> bool {
    let Some(it) = item_of(h, i) else { return false };
    write(out, &details(&it)[..DETAILS]);
    true
}

extern "C" fn num_tags(_t: This, h: u64, i: u32) -> u32 {
    item_of(h, i).map(|it| it.tags.len() as u32).unwrap_or(0)
}

extern "C" fn tag(_t: This, h: u64, i: u32, tag: u32, buf: *mut c_char, len: u32) -> bool {
    let Some((t, _)) = item_of(h, i).and_then(|it| it.tags.get(tag as usize).cloned()) else { return false };
    copy_out(&t, buf, len as usize);
    true
}

extern "C" fn tag_display(_t: This, h: u64, i: u32, tag: u32, buf: *mut c_char, len: u32) -> bool {
    let Some((t, d)) = item_of(h, i).and_then(|it| it.tags.get(tag as usize).cloned()) else { return false };
    copy_out(if d.is_empty() { &t } else { &d }, buf, len as usize);
    true
}

extern "C" fn preview_url(_t: This, h: u64, i: u32, buf: *mut c_char, len: u32) -> bool {
    let Some(it) = item_of(h, i) else { return false };
    copy_out(&it.preview_url, buf, len as usize);
    true
}

extern "C" fn metadata(_t: This, h: u64, i: u32, buf: *mut c_char, len: u32) -> bool {
    let Some(it) = item_of(h, i) else { return false };
    copy_out(&it.metadata, buf, len as usize);
    true
}

extern "C" fn children(_t: This, h: u64, i: u32, out: *mut u64, max: u32) -> bool {
    let Some(it) = item_of(h, i) else { return false };
    for (k, id) in it.children.iter().take(max as usize).enumerate() {
        if !out.is_null() {
            unsafe { out.add(k).write_unaligned(*id) };
        }
    }
    true
}

extern "C" fn statistic(_t: This, h: u64, i: u32, stat: i32, out: *mut u64) -> bool {
    let Some(v) = item_of(h, i).and_then(|it| it.stats.iter().find(|(s, _)| *s == stat).map(|(_, v)| *v)) else { return false };
    put(out, v);
    true
}

extern "C" fn num_previews(_t: This, h: u64, i: u32) -> u32 {
    item_of(h, i).map(|it| it.previews.len() as u32).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn preview(_t: This, h: u64, i: u32, p: u32, url: *mut c_char, url_len: u32, name: *mut c_char, name_len: u32, kind: *mut i32) -> bool {
    let Some((u, t, n)) = item_of(h, i).and_then(|it| it.previews.get(p as usize).cloned()) else { return false };
    copy_out(&u, url, url_len as usize);
    copy_out(&n, name, name_len as usize);
    put(kind, t);
    true
}

extern "C" fn num_kv(_t: This, h: u64, i: u32) -> u32 {
    item_of(h, i).map(|it| it.kv.len() as u32).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn kv(_t: This, h: u64, i: u32, k: u32, key: *mut c_char, key_len: u32, value: *mut c_char, value_len: u32) -> bool {
    let Some((a, b)) = item_of(h, i).and_then(|it| it.kv.get(k as usize).cloned()) else { return false };
    copy_out(&a, key, key_len as usize);
    copy_out(&b, value, value_len as usize);
    true
}

extern "C" fn first_kv(_t: This, h: u64, i: u32, key: *const c_char, value: *mut c_char, value_len: u32) -> bool {
    let key = unsafe { text(key) };
    let Some(v) = item_of(h, i).and_then(|it| it.kv.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())) else { return false };
    copy_out(&v, value, value_len as usize);
    true
}

extern "C" fn release(_t: This, h: u64) -> bool {
    u().queries.remove(&h).is_some()
}

extern "C" fn add_required_tag(_t: This, h: u64, tag: *const c_char) -> bool {
    let t = unsafe { text(tag) };
    with_query(h, |q| q.required_tags.push(t))
}

/// SteamParamStringArray_t: const char** strings, int32 count.
fn string_array(p: *const u8) -> Vec<String> {
    if p.is_null() {
        return Vec::new();
    }
    let w = size_of::<usize>();
    let d = slice(p, w + 4);
    let list = usize::from_le_bytes(d[..w].try_into().unwrap()) as *const *const c_char;
    let n = i32::from_le_bytes(d[w..w + 4].try_into().unwrap()).clamp(0, 1024) as usize;
    if list.is_null() {
        return Vec::new();
    }
    (0..n).map(|i| unsafe { text(*list.add(i)) }).collect()
}

extern "C" fn add_tag_group(_t: This, h: u64, tags: *const u8) -> bool {
    let g = string_array(tags);
    with_query(h, |q| q.tag_groups.push(g))
}

extern "C" fn add_excluded_tag(_t: This, h: u64, tag: *const c_char) -> bool {
    let t = unsafe { text(tag) };
    with_query(h, |q| q.excluded_tags.push(t))
}

macro_rules! flag {
    ($name:ident, $field:ident) => {
        extern "C" fn $name(_t: This, h: u64, on: bool) -> bool {
            with_query(h, |q| q.$field = on)
        }
    };
}
flag!(only_ids, only_ids);
flag!(return_kv, kv_tags);
flag!(long_description, long_description);
flag!(return_metadata, metadata);
flag!(return_children, children);
flag!(return_previews, previews);
flag!(total_only, total_only);
flag!(match_any, match_any);

extern "C" fn playtime_days(_t: This, h: u64, days: u32) -> bool {
    with_query(h, |q| q.playtime_days = days)
}

extern "C" fn language(_t: This, h: u64, l: *const c_char) -> bool {
    let l = unsafe { text(l) };
    with_query(h, |q| q.language = l)
}

extern "C" fn max_age(_t: This, h: u64, seconds: u32) -> bool {
    with_query(h, |q| q.max_age = seconds)
}

extern "C" fn cloud_filename(_t: This, h: u64, name: *const c_char) -> bool {
    let n = unsafe { text(name) };
    with_query(h, |q| q.cloud_filename = n)
}

extern "C" fn search(_t: This, h: u64, s: *const c_char) -> bool {
    let s = unsafe { text(s) };
    with_query(h, |q| q.search = s)
}

extern "C" fn trend_days(_t: This, h: u64, days: u32) -> bool {
    with_query(h, |q| q.trend_days = days)
}

extern "C" fn created_range(_t: This, h: u64, start: u32, end: u32) -> bool {
    with_query(h, |q| q.created = (start, end))
}

extern "C" fn updated_range(_t: This, h: u64, start: u32, end: u32) -> bool {
    with_query(h, |q| q.updated = (start, end))
}

extern "C" fn add_kv(_t: This, h: u64, key: *const c_char, value: *const c_char) -> bool {
    let (k, v) = unsafe { (text(key), text(value)) };
    with_query(h, |q| q.kv.push((k, v)))
}

/// SteamUGCRequestUGCDetailsResult_t: details (the common layout) then "cached".
extern "C" fn request_details(_t: This, id: u64, _max_age: u32) -> u64 {
    let call = lock().new_call();
    std::thread::spawn(move || {
        let item = match crate::ipc::request(Request::UgcQuery(Box::new(UgcQuery { kind: 2, ids: vec![id], long_description: true, ..Default::default() }))) {
            Some(Reply::UgcResults { items, .. }) => items.into_iter().next(),
            _ => None,
        };
        let mut b = details(&item.clone().unwrap_or(UgcItem { id, result: FAIL, ..Default::default() }));
        b.extend_from_slice(&[0u8; 8]);
        lock().complete(call, REQUEST_DETAILS_RESULT, b, item.is_none());
    });
    call
}

// ------------------------------------------------------------ publishing

fn with_update(h: u64, f: impl FnOnce(&mut UgcUpdate)) -> bool {
    match u().updates.get_mut(&h) {
        Some(st) if st.status == 0 => {
            f(&mut st.update);
            true
        }
        _ => false,
    }
}

/// CreateItemResult_t: EResult (0), PublishedFileId_t (8), bool needs_agreement (16).
extern "C" fn create_item(_t: This, app: u32, kind: i32) -> u64 {
    let call = lock().new_call();
    std::thread::spawn(move || {
        let (eresult, id, needs_agreement) = match crate::ipc::request(Request::UgcCreateItem { consumer_app: app, file_type: kind }) {
            Some(Reply::UgcCreated { eresult, id, needs_agreement }) => (eresult, id, needs_agreement),
            _ => (FAIL, 0, false),
        };
        crate::log!("ugc: create item (app {app}, type {kind}): eresult {eresult}, id {id}");
        let mut b = Bytes::new(24);
        b.i32(0, eresult).u64(8, id).u8(16, needs_agreement as u8);
        lock().complete(call, CREATE_ITEM_RESULT, b.0, eresult != OK);
    });
    call
}

extern "C" fn start_update(_t: This, app: u32, id: u64) -> u64 {
    if id == 0 {
        return INVALID;
    }
    let mut u = u();
    let h = u.next;
    u.next += 1;
    u.updates.insert(
        h,
        UpdateState {
            update: UgcUpdate { consumer_app: app, id, ..Default::default() },
            status: 0,
            processed: 0,
            total: 0,
        },
    );
    h
}

extern "C" fn set_item_title(_t: This, h: u64, title: *const c_char) -> bool {
    let s = unsafe { text(title) };
    with_update(h, |u| u.title = Some(s))
}

extern "C" fn set_item_description(_t: This, h: u64, desc: *const c_char) -> bool {
    let s = unsafe { text(desc) };
    with_update(h, |u| u.description = Some(s))
}

extern "C" fn set_item_language(_t: This, h: u64, lang: *const c_char) -> bool {
    let s = unsafe { text(lang) };
    with_update(h, |u| u.language = Some(s))
}

extern "C" fn set_item_metadata(_t: This, h: u64, meta: *const c_char) -> bool {
    let s = unsafe { text(meta) };
    with_update(h, |u| u.metadata = Some(s))
}

extern "C" fn set_item_visibility(_t: This, h: u64, vis: i32) -> bool {
    with_update(h, |u| u.visibility = Some(vis))
}

extern "C" fn set_item_tags(_t: This, h: u64, tags: *const u8) -> bool {
    let list = string_array(tags);
    with_update(h, |u| u.tags = Some(list))
}

extern "C" fn set_item_content(_t: This, h: u64, folder: *const c_char) -> bool {
    let s = unsafe { text(folder) };
    if s.is_empty() {
        return false;
    }
    with_update(h, |u| u.content_path = Some(s))
}

extern "C" fn set_item_preview(_t: This, h: u64, preview: *const c_char) -> bool {
    let s = unsafe { text(preview) };
    if s.is_empty() {
        return false;
    }
    with_update(h, |u| u.preview_path = Some(s))
}

extern "C" fn remove_all_item_kv(_t: This, h: u64) -> bool {
    with_update(h, |u| {
        u.clear_kv_tags = true;
        u.add_kv_tags.clear();
    })
}

extern "C" fn remove_item_kv(_t: This, h: u64, key: *const c_char) -> bool {
    let k = unsafe { text(key) };
    if k.is_empty() {
        return false;
    }
    with_update(h, |u| u.remove_kv_keys.push(k))
}

extern "C" fn add_item_kv(_t: This, h: u64, key: *const c_char, value: *const c_char) -> bool {
    let (k, v) = unsafe { (text(key), text(value)) };
    if k.is_empty() {
        return false;
    }
    with_update(h, |u| u.add_kv_tags.push((k, v)))
}

/// SubmitItemUpdateResult_t: EResult (0), bool needs_agreement (4), PublishedFileId_t (8).
extern "C" fn submit_update(_t: This, h: u64, note: *const c_char) -> u64 {
    let note = unsafe { text(note) };
    let upd = {
        let mut g = u();
        let Some(st) = g.updates.get_mut(&h) else {
            let mut b = Bytes::new(16);
            b.i32(0, FAIL);
            let mut s = lock();
            let call = s.new_call();
            s.complete(call, SUBMIT_ITEM_UPDATE_RESULT, b.0, true);
            return call;
        };
        st.update.change_note = note;
        let total = st
            .update
            .content_path
            .as_deref()
            .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()))
            .unwrap_or(0)
            + st.update
                .preview_path
                .as_deref()
                .and_then(|p| std::fs::metadata(p).ok().map(|m| m.len()))
                .unwrap_or(0);
        st.status = if st.update.content_path.is_some() {
            3 // UploadingContent
        } else if st.update.preview_path.is_some() {
            4 // UploadingPreviewFile
        } else {
            5 // CommittingChanges
        };
        st.processed = 0;
        st.total = total;
        st.update.clone()
    };
    let item_id = upd.id;
    let call = lock().new_call();
    std::thread::spawn(move || {
        let (eresult, id, needs_agreement) = match crate::ipc::request(Request::UgcUpdateItem(Box::new(upd))) {
            Some(Reply::UgcUpdated { eresult, id, needs_agreement }) => (eresult, id, needs_agreement),
            _ => (FAIL, item_id, false),
        };
        if let Some(st) = u().updates.get_mut(&h) {
            if eresult == OK {
                st.processed = st.total;
            }
            st.status = 0;
        }
        crate::log!("ugc: submit update {h} (item {id}): eresult {eresult}");
        let mut b = Bytes::new(16);
        b.i32(0, eresult).u8(4, needs_agreement as u8).u64(8, id);
        lock().complete(call, SUBMIT_ITEM_UPDATE_RESULT, b.0, eresult != OK);
    });
    call
}

extern "C" fn update_progress(_t: This, h: u64, processed: *mut u64, total: *mut u64) -> i32 {
    let g = u();
    match g.updates.get(&h) {
        Some(st) => {
            put(processed, st.processed);
            put(total, st.total);
            st.status
        }
        None => {
            put(processed, 0);
            put(total, 0);
            0
        }
    }
}

/// DeleteItemResult_t: EResult (0), PublishedFileId_t (8).
extern "C" fn delete_item(_t: This, id: u64) -> u64 {
    let call = lock().new_call();
    std::thread::spawn(move || {
        let eresult = match crate::ipc::request(Request::UgcDeleteItem { id }) {
            Some(Reply::Result { eresult }) => eresult,
            _ => FAIL,
        };
        let mut b = Bytes::new(16);
        b.i32(0, eresult).u64(8, id);
        lock().complete(call, DELETE_ITEM_RESULT, b.0, eresult != OK);
    });
    call
}

// --------------------------------------------------- votes and favorites

/// Run `req` in the background and finish an API call with `make(reply)`.
fn call(req: Request, callback: i32, make: impl FnOnce(Option<Reply>) -> Vec<u8> + Send + 'static) -> u64 {
    let call = lock().new_call();
    std::thread::spawn(move || {
        let data = make(crate::ipc::request(req));
        lock().complete(call, callback, data, false);
    });
    call
}

fn eresult(r: &Option<Reply>) -> i32 {
    match r {
        Some(Reply::Result { eresult }) => *eresult,
        _ => FAIL,
    }
}

extern "C" fn set_vote(_t: This, id: u64, up: bool) -> u64 {
    call(Request::UgcVote { id, up }, SET_VOTE_RESULT, move |r| {
        let mut b = Bytes::new(16);
        b.u64(0, id).i32(8, eresult(&r)).u8(12, up as u8);
        b.0
    })
}

extern "C" fn get_vote(_t: This, id: u64) -> u64 {
    call(Request::UgcGetVote { id }, GET_VOTE_RESULT, move |r| {
        let mut b = Bytes::new(16);
        match r {
            Some(Reply::UgcVote { eresult, up, down, skipped }) => b.u64(0, id).i32(8, eresult).u8(12, up as u8).u8(13, down as u8).u8(14, skipped as u8),
            _ => b.u64(0, id).i32(8, FAIL),
        };
        b.0
    })
}

fn favorite(id: u64, on: bool) -> u64 {
    call(Request::UgcSubscribe { id, list: 2, on }, FAVORITES_CHANGED, move |r| {
        let mut b = Bytes::new(16);
        b.u64(0, id).i32(8, eresult(&r)).u8(12, on as u8);
        b.0
    })
}

extern "C" fn favorite_add(_t: This, _app: u32, id: u64) -> u64 {
    favorite(id, true)
}

extern "C" fn favorite_remove(_t: This, _app: u32, id: u64) -> u64 {
    favorite(id, false)
}

// ----------------------------------------------------------- subscriptions

/// RemoteStorage(Un)SubscribePublishedFileResult_t: EResult, item.
fn subscription(id: u64, on: bool) -> u64 {
    call(Request::UgcSubscribe { id, list: 1, on }, if on { SUBSCRIBE_RESULT } else { UNSUBSCRIBE_RESULT }, move |r| {
        let result = eresult(&r);
        if result == OK {
            if let Some(list) = u().subscribed.as_mut() {
                list.retain(|x| x.id != id);
                if on {
                    list.push(UgcSubscription { id, ..Default::default() });
                }
            }
            post_subscription(id, on);
            // Steam downloads what you subscribe to.
            if on && !installed(id) {
                start_download(id);
            }
        }
        let mut b = Bytes::new(16);
        b.i32(0, result).u64(8, id);
        b.0
    })
}

extern "C" fn subscribe(_t: This, id: u64) -> u64 {
    subscription(id, true)
}

extern "C" fn unsubscribe(_t: This, id: u64) -> u64 {
    subscription(id, false)
}

/// RemoteStoragePublishedFile(Un)Subscribed_t: item, app.
fn post_subscription(id: u64, on: bool) {
    let mut b = Bytes::new(16);
    b.u64(0, id).u32(8, app_id());
    lock().post(if on { FILE_SUBSCRIBED } else { FILE_UNSUBSCRIBED }, b.0);
}

/// The subscriptions (loaded once; offline: what's installed).
fn subscribed() -> Vec<UgcSubscription> {
    if let Some(list) = u().subscribed.clone() {
        return list;
    }
    let list = load().unwrap_or_else(|| installed_items().into_iter().map(|id| UgcSubscription { id, ..Default::default() }).collect());
    keep(list.clone());
    list
}

/// A question about the subscriptions, to Aurora.
fn ask(req: Request) -> Option<Reply> {
    #[cfg(test)]
    if let Some(aurora) = tests::AURORA.with_borrow(|a| a.clone()) {
        return aurora(req);
    }
    crate::ipc::request(req)
}

fn load() -> Option<Vec<UgcSubscription>> {
    match ask(Request::UgcSubscribed) {
        Some(Reply::UgcSubscriptions { items }) => Some(items),
        _ => None,
    }
}

fn keep(list: Vec<UgcSubscription>) {
    crate::log!("ugc: {} subscribed item(s), {} turned off", list.len(), list.iter().filter(|s| s.disabled).count());
    u().subscribed = Some(list.clone());
    // Like Steam: subscribed items the game can't find yet get downloaded.
    for s in list.iter().filter(|s| !installed(s.id)) {
        start_download(s.id);
    }
}

/// The player changed the subscriptions, their order, or turned some off or on
/// while the game runs. UserSubscribedItemsListChanged_t: app.
pub fn subscriptions_changed() {
    let before = u().subscribed.clone();
    if let Some(before) = before
        && let Some(now) = load()
    {
        keep(now.clone());
        let missing = |from: &[UgcSubscription], to: &[UgcSubscription]| from.iter().map(|s| s.id).filter(|id| !to.iter().any(|s| s.id == *id)).collect::<Vec<_>>();
        missing(&now, &before).into_iter().for_each(|id| post_subscription(id, true));
        missing(&before, &now).into_iter().for_each(|id| post_subscription(id, false));
    }
    let mut b = Bytes::new(4);
    b.u32(0, app_id());
    lock().post(SUBSCRIPTIONS_CHANGED, b.0);
}

/// What a game gets: an item that is turned off counts as not subscribed,
/// unless the game asks for `all` of them.
fn listed(list: &[UgcSubscription], all: bool) -> Vec<u64> {
    list.iter().filter(|s| all || !s.disabled).map(|s| s.id).collect()
}

extern "C" fn count(t: This) -> u32 {
    count_all(t, false)
}

extern "C" fn count_all(_t: This, all: bool) -> u32 {
    listed(&subscribed(), all).len() as u32
}

extern "C" fn items(t: This, out: *mut u64, max: u32) -> u32 {
    items_all(t, out, max, false)
}

extern "C" fn items_all(_t: This, out: *mut u64, max: u32, all: bool) -> u32 {
    let list = listed(&subscribed(), all);
    let n = list.len().min(max as usize);
    for (i, id) in list.iter().take(n).enumerate() {
        if !out.is_null() {
            unsafe { out.add(i).write_unaligned(*id) };
        }
    }
    n as u32
}

/// Items that the game names, as `ids` and `n` of a call.
fn named(ids: *const u64, n: u32) -> Vec<u64> {
    if ids.is_null() {
        return Vec::new();
    }
    (0..n as usize).map(|i| unsafe { ids.add(i).read_unaligned() }).collect()
}

/// The game changes the list for the player. False when Aurora can't keep it.
fn save(list: Vec<UgcSubscription>) -> bool {
    let kept = matches!(ask(Request::UgcSaveSubscriptions { items: list.clone() }), Some(Reply::Ok));
    crate::log!("ugc: subscriptions changed by the game: {}", if kept { "kept" } else { "refused" });
    if kept {
        u().subscribed = Some(list);
    }
    kept
}

extern "C" fn set_disabled(_t: This, ids: *const u64, n: u32, disabled: bool) -> bool {
    let mut list = subscribed();
    turn(&mut list, &named(ids, n), disabled);
    save(list)
}

fn turn(list: &mut [UgcSubscription], ids: &[u64], disabled: bool) {
    let ids: HashSet<u64> = ids.iter().copied().collect();
    list.iter_mut().filter(|s| ids.contains(&s.id)).for_each(|s| s.disabled = disabled);
}

extern "C" fn set_load_order(_t: This, ids: *const u64, n: u32) -> bool {
    let mut list = subscribed();
    put_in_order(&mut list, &named(ids, n));
    save(list)
}

/// Items that are not in `ids` come after them, the oldest subscription first.
fn put_in_order(list: &mut [UgcSubscription], ids: &[u64]) {
    let mut place = HashMap::new();
    for (i, id) in ids.iter().enumerate() {
        place.entry(*id).or_insert(i);
    }
    list.sort_by_key(|s| (place.get(&s.id).copied().unwrap_or(usize::MAX), s.since));
    // The order is a choice from now on, also for items without a time.
    list.iter_mut().for_each(|s| s.since = s.since.max(1));
}

/// EItemState: 1 subscribed, 2 legacy, 4 installed, 16 downloading, 32
/// download pending, 64 turned off here. The SDK's header says that such an item
/// "shouldn't be considered subscribed", so it doesn't have the 1: a game that
/// doesn't know the 64 leaves it out as well.
extern "C" fn state(_t: This, id: u64) -> u32 {
    let sub = match subscribed().iter().find(|s| s.id == id) {
        Some(s) if s.disabled => 64,
        Some(_) => 1,
        None => 0,
    };
    let (downloading, pending) = {
        let u = u();
        (u.downloading.contains_key(&id), u.queued.contains(&id))
    };
    let installed = installed(id);
    let legacy = installed && legacy_file(id).is_some();
    sub | if legacy { 2 } else { 0 } | if installed { 4 } else { 0 } | if downloading { 16 } else { 0 } | if pending && !downloading { 32 } else { 0 }
}

// ---------------------------------------------------------------- content

fn workshop_dir() -> Option<PathBuf> {
    let g = lock();
    let s = g.session.as_ref()?;
    let dir = PathBuf::from(&s.install_dir);
    let steamapps = dir.parent()?.parent()?;
    Some(steamapps.join("workshop").join("content").join(s.app_id.to_string()))
}

fn installed_items() -> Vec<u64> {
    let Some(dir) = workshop_dir() else { return Vec::new() };
    let mut out: Vec<u64> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default();
    out.sort_unstable();
    out
}

fn item_dir(id: u64) -> Option<PathBuf> {
    workshop_dir().map(|d| d.join(id.to_string()))
}

/// Installed: the folder exists and has something in it, more than the start of
/// a download (and isn't downloading).
fn installed(id: u64) -> bool {
    if u().downloading.contains_key(&id) {
        return false;
    }
    item_dir(id).and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|rd| rd.flatten().any(|e| !e.file_name().to_string_lossy().ends_with(".sirpart")))
}

fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()).unwrap_or(0)
}

/// A legacy item's one file. The record of the installed items
/// (`appworkshop_<app>.acf`) has its handle, whether Steam or Aurora wrote it.
fn legacy_file(id: u64) -> Option<PathBuf> {
    legacy_file_of(&workshop_dir()?, id)
}

fn legacy_file_of(content: &std::path::Path, id: u64) -> Option<PathBuf> {
    let app = content.file_name()?.to_str()?;
    let handle = legacy_handle(content.parent()?.parent()?.join(format!("appworkshop_{app}.acf")), id)?;
    let file = content.join(id.to_string()).join(format!("{handle}_legacy.bin"));
    file.is_file().then_some(file)
}

/// The `ugchandle` of an item in this record. Games ask for the state of all
/// their items again and again, so the file is only read when it has changed.
fn legacy_handle(record: PathBuf, id: u64) -> Option<u64> {
    /// The path, time and size of the record, and its handles.
    type Known = ((PathBuf, std::time::SystemTime, u64), HashMap<u64, u64>);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let meta = std::fs::metadata(&record).ok()?;
    let stamp = (record, meta.modified().ok()?, meta.len());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.as_ref().is_none_or(|k| k.0 != stamp) {
        let doc = vdf::parse(&std::fs::read_to_string(&stamp.0).ok()?).ok()?;
        let items = doc.path(&["AppWorkshop", "WorkshopItemDetails"]);
        let handles = items.into_iter().flat_map(|o| o.iter()).filter_map(|(id, item)| Some((id.parse().ok()?, item.as_obj()?.u64("ugchandle")?))).collect();
        *known = Some((stamp, handles));
    }
    known.as_ref()?.1.get(&id).copied()
}

extern "C" fn install_info(_t: This, id: u64, size: *mut u64, folder: *mut c_char, folder_size: u32, stamp: *mut u32) -> bool {
    if !installed(id) {
        return false;
    }
    let Some(dir) = item_dir(id) else { return false };
    // Like Steam: a legacy item's "folder" is the path of its one file.
    let content = legacy_file(id).unwrap_or_else(|| dir.clone());
    put(size, dir_size(&dir));
    copy_out(&content.to_string_lossy(), folder, folder_size as usize);
    let t = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as u32).unwrap_or(0);
    put(stamp, t);
    true
}

extern "C" fn download_info(_t: This, id: u64, done: *mut u64, total: *mut u64) -> bool {
    let Some(expected) = u().downloading.get(&id).copied() else { return false };
    let have = item_dir(id).map(|d| dir_size(&d)).unwrap_or(0);
    put(done, have.min(expected));
    put(total, expected);
    true
}

/// Download in the background; DownloadItemResult_t and ItemInstalled_t after.
fn start_download(id: u64) -> bool {
    {
        let mut u = u();
        if u.downloading.contains_key(&id) || !u.queued.insert(id) {
            return true;
        }
    }
    std::thread::spawn(move || {
        // One at a time, like Steam's download queue.
        static ONE: Mutex<()> = Mutex::new(());
        let _turn = ONE.lock().unwrap_or_else(|e| e.into_inner());
        u().downloading.insert(id, 0);
        crate::log!("ugc: downloading item {id}");
        let r = crate::ipc::request(Request::UgcDownload { id });
        {
            let mut u = u();
            u.downloading.remove(&id);
            u.queued.remove(&id);
        }
        let app = app_id();
        let result = match &r {
            Some(Reply::UgcDownloaded { eresult, .. }) => *eresult,
            _ => FAIL,
        };
        crate::log!("ugc: item {id} download result {result}");
        let mut b = Bytes::new(24);
        b.u32(0, app).u64(8, id).i32(16, result);
        let mut g = lock();
        g.post(DOWNLOAD_ITEM_RESULT, b.0);
        if result == OK {
            let mut b = Bytes::new(32);
            b.u32(0, app).u64(8, id);
            g.post(ITEM_INSTALLED, b.0);
        }
    });
    true
}

extern "C" fn download(_t: This, id: u64, _high_priority: bool) -> bool {
    id != 0 && start_download(id)
}

extern "C" fn start_playtime(_t: This, _ids: *const u64, _n: u32) -> u64 {
    let mut b = Bytes::new(4);
    b.i32(0, OK);
    let mut g = lock();
    let call = g.new_call();
    g.complete(call, START_PLAYTIME_RESULT, b.0, false);
    call
}

extern "C" fn stop_playtime(_t: This) -> u64 {
    let mut b = Bytes::new(4);
    b.i32(0, OK);
    let mut g = lock();
    let call = g.new_call();
    g.complete(call, STOP_PLAYTIME_RESULT, b.0, false);
    call
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_layout() {
        let it = UgcItem {
            id: 42,
            result: 1,
            title: "A map".into(),
            owner: 76561197960287930,
            tags: vec![("Maps".into(), String::new()), ("Co-op".into(), String::new())],
            file: 7,
            file_name: "map.bsp".into(),
            votes_up: 3,
            children: vec![1, 2],
            ..Default::default()
        };
        let d = details(&it);
        assert_eq!(d.len(), DETAILS_PADDED);
        assert_eq!(u64::from_le_bytes(d[0..8].try_into().unwrap()), 42);
        assert_eq!(&d[24..29], b"A map");
        assert_eq!(u64::from_le_bytes(d[8160..8168].try_into().unwrap()), 76561197960287930);
        assert_eq!(&d[8187..8197], b"Maps,Co-op");
        assert_eq!(u64::from_le_bytes(d[9216..9224].try_into().unwrap()), 7);
        assert_eq!(&d[9232..9239], b"map.bsp");
        assert_eq!(u32::from_le_bytes(d[9756..9760].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(d[9768..9772].try_into().unwrap()), 2);
        let c = query_completed(5, 1, 2, 10, "next");
        assert_eq!(c.len(), 280);
        assert_eq!(&c[21..25], b"next");
    }

    #[test]
    fn legacy_item_is_its_one_file() {
        let ws = std::env::temp_dir().join(format!("sir-ugc-legacy-{}", std::process::id()));
        let content = ws.join("content/457140");
        for id in ["42", "7"] {
            std::fs::create_dir_all(content.join(id)).unwrap();
            std::fs::write(content.join(id).join("11_legacy.bin"), b"zip").unwrap();
        }
        let acf = ws.join("appworkshop_457140.acf");
        let write = |handle: u32, seconds: u64| {
            let record = format!(r#""AppWorkshop" {{ "WorkshopItemDetails" {{ "42" {{ "manifest" "-1" "ugchandle" "{handle}" }} "7" {{ "manifest" "2" }} }} }}"#);
            std::fs::write(&acf, record).unwrap();
            std::fs::File::options().write(true).open(&acf).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
        };
        write(11, 1000);
        assert_eq!(legacy_file_of(&content, 42), Some(content.join("42/11_legacy.bin")));
        assert_eq!(legacy_file_of(&content, 7), None, "no handle in the record");
        assert_eq!(legacy_file_of(&content, 8), None);
        // Not read again while its time and size are the same.
        write(22, 1000);
        assert_eq!(legacy_file_of(&content, 42), Some(content.join("42/11_legacy.bin")));
        write(22, 1001);
        assert_eq!(legacy_file_of(&content, 42), None, "the file of that handle isn't there");
        std::fs::write(content.join("42/22_legacy.bin"), b"zip").unwrap();
        assert_eq!(legacy_file_of(&content, 42), Some(content.join("42/22_legacy.bin")));
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn a_game_gets_the_items_that_are_on_in_their_order() {
        let sub = |id, since, disabled| UgcSubscription { id, since, disabled };
        let mut list = vec![sub(1, 40, false), sub(2, 30, true), sub(3, 20, false), sub(4, 10, false)];
        assert_eq!((listed(&list, false), listed(&list, true)), (vec![1, 3, 4], vec![1, 2, 3, 4]));
        turn(&mut list, &[2, 3, 99], true);
        assert_eq!(listed(&list, false), [1, 4]);
        turn(&mut list, &[3], false);
        // A part of them, one twice and one that the player doesn't have.
        put_in_order(&mut list, &[3, 77, 1, 3]);
        assert_eq!(listed(&list, true), [3, 1, 4, 2]);
        assert_eq!(listed(&list, false), [3, 1, 4]);
        put_in_order(&mut list, &[]);
        assert_eq!(listed(&list, true), [4, 3, 2, 1]);
        let mut found = vec![sub(1, 0, false), sub(2, 0, true)];
        put_in_order(&mut found, &[2, 1]);
        assert_eq!(found, [sub(2, 1, true), sub(1, 1, false)], "a time of 0 would say that nobody chose the place");
    }

    type Aurora = std::rc::Rc<dyn Fn(Request) -> Option<Reply>>;
    thread_local! {
        /// What answers in the place of Aurora, for the test of this thread.
        pub(super) static AURORA: std::cell::RefCell<Option<Aurora>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn the_calls_of_a_game_reach_aurora_and_back() {
        use std::rc::Rc;
        let sub = |id, since, disabled| UgcSubscription { id, since, disabled };
        // The list as Aurora has it, and whether it can be written.
        let kept = Rc::new(std::cell::RefCell::new((vec![sub(1, 40, false), sub(2, 30, true), sub(3, 20, false)], true)));
        let aurora = kept.clone();
        AURORA.set(Some(Rc::new(move |req| match req {
            Request::UgcSubscribed => Some(Reply::UgcSubscriptions { items: aurora.borrow().0.clone() }),
            Request::UgcSaveSubscriptions { .. } if !aurora.borrow().1 => Some(Reply::Err { message: "Steam runs".into() }),
            Request::UgcSaveSubscriptions { items } => {
                aurora.borrow_mut().0 = items;
                Some(Reply::Ok)
            }
            _ => None,
        })));
        u().subscribed = None;
        let this = std::ptr::null_mut();
        let get = |all: bool| {
            let mut out = [0u64; 9];
            let n = if all { items_all(this, out.as_mut_ptr(), 9, true) } else { items(this, out.as_mut_ptr(), 9) };
            assert_eq!(n, if all { count_all(this, true) } else { count(this) });
            out[..n as usize].to_vec()
        };
        assert_eq!((get(false), get(true)), (vec![1, 3], vec![1, 2, 3]));
        assert_eq!((state(this, 1) & 65, state(this, 2) & 65, state(this, 9) & 65), (1, 64, 0));
        // Fewer places than items, and none.
        let mut two = [0u64; 2];
        assert_eq!((items_all(this, two.as_mut_ptr(), 2, true), two), (2, [1, 2]));
        assert_eq!(items_all(this, std::ptr::null_mut(), 9, true), 3);

        assert!(set_disabled(this, [1u64, 9].as_ptr(), 2, true) && set_disabled(this, [2u64].as_ptr(), 1, false));
        assert!(set_load_order(this, [3u64, 1].as_ptr(), 2));
        assert_eq!(kept.borrow().0, [sub(3, 20, false), sub(1, 40, true), sub(2, 30, false)]);
        assert_eq!(get(true), [3, 1, 2]);
        // A list that Aurora can't write now: the call says so, and nothing changes.
        kept.borrow_mut().1 = false;
        assert!(!set_disabled(this, [3u64].as_ptr(), 1, true) && !set_load_order(this, [2u64].as_ptr(), 1));
        assert_eq!(get(true), [3, 1, 2]);
        assert!(!set_disabled(this, std::ptr::null(), 5, true));

        // The player changes the list beside the game: one item came, one went, one is off.
        kept.borrow_mut().0 = vec![sub(4, 50, false), sub(2, 30, true), sub(3, 20, false)];
        subscriptions_changed();
        assert_eq!((get(false), get(true)), (vec![4, 3], vec![4, 2, 3]));
        let posted = |kind: i32| lock().queue.iter().filter(|c| c.0 == kind).map(|c| c.1.clone()).collect::<Vec<_>>();
        let items = |kind| posted(kind).iter().map(|d| u64::from_le_bytes(d[..8].try_into().unwrap())).collect::<Vec<_>>();
        assert_eq!((items(FILE_SUBSCRIBED), items(FILE_UNSUBSCRIBED), posted(SUBSCRIPTIONS_CHANGED)), (vec![4], vec![1], vec![vec![0; 4]]));
        // Aurora has gone: the list stays as it was.
        AURORA.set(Some(Rc::new(|_| None)));
        subscriptions_changed();
        assert_eq!(get(true), [4, 2, 3]);
        AURORA.set(None);
        u().subscribed = None;
    }

    #[test]
    fn query_builder() {
        let h = create_all_page(std::ptr::null_mut(), 0, 0, 480, 480, 1);
        let tag = c"Maps";
        assert!(add_required_tag(std::ptr::null_mut(), h, tag.as_ptr()));
        assert!(only_ids(std::ptr::null_mut(), h, true));
        assert!(!only_ids(std::ptr::null_mut(), h + 1000, true));
        let q = u().queries[&h].0.clone();
        assert_eq!((q.kind, q.consumer_app, q.required_tags.as_slice(), q.only_ids), (1, 480, &["Maps".to_string()][..], true));
        assert!(release(std::ptr::null_mut(), h));
    }
}
