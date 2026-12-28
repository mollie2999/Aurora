//! The key in windows of Wayland, which only the desktop sees. It is asked
//! through its portal, `org.freedesktop.portal.GlobalShortcuts`. The desktop has
//! the last word on the key: GNOME and KDE ask the person, Hyprland wants a line
//! in its configuration (see [`super::hyprland_line`]).

use super::{KeyState, SHORTCUT, Seen, app_id};
use futures_util::StreamExt;
use std::collections::HashMap;
use tokio::sync::oneshot;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, Message, MessageStream, Proxy};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";

type Options<'a> = HashMap<&'a str, Value<'a>>;

/// The shortcut goes with the thread, which ends when this is dropped.
pub struct Watch(#[allow(dead_code)] oneshot::Sender<()>);

impl Watch {
    /// `symbol` is the name of the key that is proposed to the desktop.
    pub fn start(symbol: &'static str, state: KeyState) -> Option<Self> {
        let (watch, dropped) = oneshot::channel();
        let body = move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(async {
                tokio::select! {
                    _ = dropped => {}
                    r = run(symbol, &state) => {
                        if let Err(e) = r {
                            tracing::info!("voice: the desktop offers no global shortcuts ({e})");
                        }
                    }
                }
            });
            state.set(Seen::Desktop, false);
        };
        std::thread::Builder::new().name("voice-key-portal".into()).spawn(body).ok()?;
        Some(Self(watch))
    }
}

async fn run(symbol: &str, state: &KeyState) -> zbus::Result<()> {
    let conn = Connection::session().await?;
    // Without a name the desktop refuses shortcuts. In a Flatpak it knows the
    // name by itself, and an older portal has no such call.
    let registry = Proxy::new(&conn, PORTAL, PATH, "org.freedesktop.host.portal.Registry").await?;
    if let Err(e) = registry.call::<_, _, ()>("Register", &(app_id(), Options::new())).await {
        tracing::info!("voice: the desktop doesn't take the name {} ({e})", app_id());
    }
    let portal = Proxy::new(&conn, PORTAL, PATH, SHORTCUTS).await?;
    let mut signals = portal.receive_all_signals().await?;

    let options = Options::from([("handle_token", "aurora_session".into()), ("session_handle_token", "aurora_voice".into())]);
    let answer = ask(&conn, &portal, "aurora_session", "CreateSession", &(options,)).await?;
    // It is a string by mistake of the interface, and has to stay one.
    let session = answer.get("session_handle").and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
    let session = ObjectPath::try_from(session)?;

    let key = Options::from([("description", i18n::t!("Microphone in voice chat").into()), ("preferred_trigger", symbol.into())]);
    let options = Options::from([("handle_token", "aurora_bind".into())]);
    ask(&conn, &portal, "aurora_bind", "BindShortcuts", &(&session, vec![(SHORTCUT, key)], "", options)).await?;

    while let Some(signal) = signals.next().await {
        let down = match signal.header().member().map(|m| m.as_str()) {
            Some("Activated") => true,
            Some("Deactivated") => false,
            _ => continue,
        };
        let body = signal.body();
        let (of, name, _, _): (OwnedObjectPath, String, u64, HashMap<String, OwnedValue>) = body.deserialize()?;
        if *of == session && name == SHORTCUT {
            state.set(Seen::Desktop, down);
        }
    }
    Ok(())
}

/// Calls the portal and waits for the answer, which comes as a signal of its
/// own from an object named after `token`.
async fn ask<B>(conn: &Connection, portal: &Proxy<'_>, token: &str, method: &str, body: &B) -> zbus::Result<HashMap<String, OwnedValue>>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let sender = conn.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("org.freedesktop.portal.Request")?.member("Response")?.path(path)?.build();
    let mut answers = MessageStream::for_match_rule(rule, conn, None).await?;
    portal.call_method(method, body).await?;
    let answer: Message = answers.next().await.ok_or(zbus::Error::InvalidReply)??;
    match answer.body().deserialize()? {
        (0u32, results) => Ok(results),
        (code, _) => Err(zbus::Error::Failure(format!("{method} was answered with {code}"))),
    }
}
