//! Watching a Steam broadcast, with the requests of Steam's own page. A friend
//! who doesn't broadcast yet is asked first: Steam answers "waiting" until they
//! have agreed, and sends a picture only as long as somebody watches.

use crate::market::Web;
use model::SteamId;
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The other person has to agree.
    Approval,
    Start,
    Reconnect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Offline,
    TooManyBroadcasts,
    TooManyViewers,
    System,
    Restricted,
    Quality,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// As Steam sent it: check it before a player gets it.
    pub hls_url: String,
    pub auth_params: String,
    pub title: String,
    pub viewers: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Wait(Wait),
    Ready(Stream),
    Refused(Refusal),
}

/// What an answer needs besides [`Answer`] to go on.
struct Next {
    broadcast: String,
    viewer: String,
    /// Until the next question, or between two signs that somebody watches.
    pause: Duration,
}

/// How long Steam's page waits for the other person.
const PATIENCE: Duration = Duration::from_secs(60);

/// Ask until there is a picture or a refusal, then tell Steam at its pace that
/// somebody watches. Ends when the task is stopped.
pub(crate) async fn watch(web: &Web, steam_id: SteamId, tell: impl Fn(Answer)) {
    let mut viewer = "0".to_string();
    let mut asked = Instant::now();
    let next = loop {
        let Some((answer, next)) = ask(web, steam_id, &viewer).await.map(|v| read(&v)) else { return tell(Answer::Refused(Refusal::Failed)) };
        if !next.viewer.is_empty() {
            viewer = next.viewer.clone();
        }
        let approval = answer == Answer::Wait(Wait::Approval);
        if approval && asked.elapsed() > PATIENCE {
            return tell(Answer::Refused(Refusal::Offline));
        }
        let (done, refused) = (matches!(answer, Answer::Ready(_)), matches!(answer, Answer::Refused(_)));
        tell(answer);
        if refused {
            return;
        }
        if done {
            break next;
        }
        if !approval {
            asked = Instant::now();
        }
        // Every 5 seconds at first, as long as the question is fresh.
        let fresh = approval && asked.elapsed() <= PATIENCE / 2;
        tokio::time::sleep(if fresh { Duration::from_secs(5) } else { next.pause }).await;
    };
    loop {
        tokio::time::sleep(next.pause).await;
        let form = [("steamid", steam_id.to_string()), ("broadcastid", next.broadcast.clone()), ("viewertoken", viewer.clone())];
        if let Err(e) = web.http.post("https://steamcommunity.com/broadcast/heartbeat/").form(&form).send().await {
            tracing::info!("broadcast: {}", e.without_url());
        }
    }
}

async fn ask(web: &Web, steam_id: SteamId, viewer: &str) -> Option<Value> {
    let query = [("steamid", steam_id.to_string()), ("broadcastid", "0".into()), ("viewertoken", viewer.into()), ("sessionid", web.session_id.clone())];
    let request = web.http.get("https://steamcommunity.com/broadcast/getbroadcastmpd/").query(&query).timeout(Duration::from_secs(12));
    let answer = async { request.send().await?.error_for_status()?.json().await }.await;
    // The address holds the session.
    answer.map_err(|e: reqwest::Error| tracing::info!("broadcast: {}", e.without_url())).ok()
}

fn read(v: &Value) -> (Answer, Next) {
    let text = |key: &str| match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let number = |key: &str| text(key).parse::<u64>().ok();
    let mut pause = Duration::from_millis(number("retry").unwrap_or(5_000).clamp(1_000, 60_000));
    let answer = match v["success"].as_str().unwrap_or_default() {
        "ready" => {
            pause = Duration::from_secs(number("heartbeat_interval").unwrap_or(30).clamp(5, 600));
            let viewers = number("num_viewers").or_else(|| number("num_view")).unwrap_or(0);
            let stream = Stream { hls_url: text("hls_url"), auth_params: text("cdn_auth_url_parameters"), title: text("title"), viewers };
            if stream.hls_url.is_empty() { Answer::Refused(Refusal::Failed) } else { Answer::Ready(stream) }
        }
        "waiting" => Answer::Wait(Wait::Approval),
        "waiting_for_start" => Answer::Wait(Wait::Start),
        "waiting_for_reconnect" => Answer::Wait(Wait::Reconnect),
        "too_many_broadcasts" | "noservers" => Answer::Refused(Refusal::TooManyBroadcasts),
        "too_many_viewers" => Answer::Refused(Refusal::TooManyViewers),
        "system_not_supported" => Answer::Refused(Refusal::System),
        "user_restricted" => Answer::Refused(Refusal::Restricted),
        "poor_upload_quality" => Answer::Refused(Refusal::Quality),
        "request_failed" => Answer::Refused(Refusal::Failed),
        _ => Answer::Refused(Refusal::Offline),
    };
    (answer, Next { broadcast: text("broadcastid"), viewer: text("viewertoken"), pause })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_is_read_as_steams_page_reads_it() {
        let ready = json!({"success": "ready", "retry": 0, "broadcastid": "77", "viewertoken": "9", "hls_url": "https://cdn.example/a.m3u8", "cdn_auth_url_parameters": "?a=1", "title": "Hi", "num_viewers": 3, "heartbeat_interval": 45});
        let (answer, next) = read(&ready);
        assert_eq!(answer, Answer::Ready(Stream { hls_url: "https://cdn.example/a.m3u8".into(), auth_params: "?a=1".into(), title: "Hi".into(), viewers: 3 }));
        assert_eq!((next.broadcast.as_str(), next.viewer.as_str(), next.pause), ("77", "9", Duration::from_secs(45)));

        let (answer, next) = read(&json!({"success": "waiting", "retry": 10_000}));
        assert_eq!((answer, next.pause), (Answer::Wait(Wait::Approval), Duration::from_secs(10)));
        for (word, refusal) in [("end", Refusal::Offline), ("unavailable", Refusal::Offline), ("user_restricted", Refusal::Restricted), ("noservers", Refusal::TooManyBroadcasts)] {
            assert_eq!(read(&json!({ "success": word })).0, Answer::Refused(refusal));
        }
        // Without an address there is nothing to play, and a pause of 0 would never stop asking.
        assert_eq!(read(&json!({"success": "ready"})).0, Answer::Refused(Refusal::Failed));
        assert_eq!(read(&json!({"success": "waiting_for_start", "retry": 0})).1.pause, Duration::from_secs(1));
    }
}
