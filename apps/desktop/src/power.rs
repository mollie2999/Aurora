//! Suspending, turning off and restarting the computer. logind does it
//! (`org.freedesktop.login1`), and says before that what this user may do.
//! Linux only: elsewhere nothing is possible.

use i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Power {
    Suspend,
    TurnOff,
    Restart,
}

impl Power {
    /// In the order of Steam's power menu.
    pub const ALL: [Self; 3] = [Self::Suspend, Self::TurnOff, Self::Restart];

    pub fn label(self) -> &'static str {
        match self {
            Self::Suspend => t!("Suspend System"),
            Self::TurnOff => t!("Turn Off System"),
            Self::Restart => t!("Restart System"),
        }
    }
}

pub use imp::{possible, run};

#[cfg(target_os = "linux")]
mod imp {
    use super::Power;
    use std::sync::mpsc;

    /// What the system lets this user do now, without a password.
    pub fn possible(ctx: &egui::Context) -> mpsc::Receiver<Vec<Power>> {
        answer(ctx, async {
            let allowed = async {
                let logind = logind().await?;
                let mut allowed = Vec::new();
                for what in Power::ALL {
                    let method = match what {
                        Power::Suspend => "CanSuspend",
                        Power::TurnOff => "CanPowerOff",
                        Power::Restart => "CanReboot",
                    };
                    // The other answers: "na", "no", and "challenge" for a
                    // password, which a controller can't type.
                    if logind.call::<_, _, String>(method, &()).await? == "yes" {
                        allowed.push(what);
                    }
                }
                zbus::Result::Ok(allowed)
            };
            allowed.await.unwrap_or_else(|e| {
                tracing::info!("the computer can't be turned off from here: {e}");
                Vec::new()
            })
        })
    }

    /// Ask the system to do it. `Ok`: it has begun.
    pub fn run(what: Power, ctx: &egui::Context) -> mpsc::Receiver<Result<(), String>> {
        let method = match what {
            Power::Suspend => "Suspend",
            Power::TurnOff => "PowerOff",
            Power::Restart => "Reboot",
        };
        answer(ctx, async move {
            // false: no question for a password, it fails then.
            let done: zbus::Result<()> = async { logind().await?.call(method, &(false,)).await }.await;
            done.map_err(|e| match e {
                zbus::Error::MethodError(_, Some(why), _) => why,
                e => e.to_string(),
            })
        })
    }

    /// The answer of `work`, from a thread of its own: the bus can be slow.
    fn answer<T: Send + 'static>(ctx: &egui::Context, work: impl Future<Output = T> + Send + 'static) -> mpsc::Receiver<T> {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("aurora-power".into()).spawn(move || {
            match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => _ = tx.send(rt.block_on(work)),
                Err(e) => tracing::warn!("the system can't be asked: {e}"),
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        if let Err(e) = spawned {
            tracing::warn!("the system can't be asked: {e}");
        }
        rx
    }

    /// logind is on the system's bus. A test only ever looks on the bus of its
    /// session, where a stub answers, so that it can't turn the computer off.
    async fn logind() -> zbus::Result<zbus::Proxy<'static>> {
        let bus = if cfg!(test) { zbus::Connection::session().await? } else { zbus::Connection::system().await? };
        zbus::Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::Power;
    use std::sync::mpsc;

    pub fn possible(_ctx: &egui::Context) -> mpsc::Receiver<Vec<Power>> {
        mpsc::channel().1
    }

    pub fn run(_what: Power, _ctx: &egui::Context) -> mpsc::Receiver<Result<(), String>> {
        mpsc::channel().1
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn only_what_logind_allows_is_offered_and_done() {
        if !crate::notify::on_a_private_bus("power::tests::only_what_logind_allows_is_offered_and_done") {
            return;
        }

        /// Answers in the place of logind and does nothing. `asked`: the calls
        /// that would have, and whether each may ask for a password.
        struct Manager {
            suspend: &'static str,
            asked: Arc<Mutex<Vec<(&'static str, bool)>>>,
        }
        #[zbus::interface(name = "org.freedesktop.login1.Manager")]
        impl Manager {
            fn can_suspend(&self) -> &str {
                self.suspend
            }
            fn can_power_off(&self) -> &str {
                "yes"
            }
            fn can_reboot(&self) -> &str {
                "challenge"
            }
            fn suspend(&self, interactive: bool) {
                self.asked.lock().unwrap().push(("Suspend", interactive));
            }
            fn power_off(&self, interactive: bool) {
                self.asked.lock().unwrap().push(("PowerOff", interactive));
            }
            fn reboot(&self, _interactive: bool) -> zbus::fdo::Result<()> {
                Err(zbus::fdo::Error::AccessDenied("Operation inhibited by a backup".into()))
            }
        }
        const PATH: &str = "/org/freedesktop/login1";
        let ctx = egui::Context::default();
        let wait = Duration::from_secs(5);
        assert_eq!(possible(&ctx).recv_timeout(wait), Ok(vec![]), "a system without logind");
        assert!(run(Power::TurnOff, &ctx).recv_timeout(wait).unwrap().is_err());

        let asked = Arc::new(Mutex::new(Vec::new()));
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let service = Manager { suspend: "yes", asked: asked.clone() };
        let bus = zbus::connection::Builder::session().unwrap().serve_at(PATH, service).unwrap().name("org.freedesktop.login1").unwrap();
        let bus = rt.block_on(bus.build()).unwrap();
        assert_eq!(possible(&ctx).recv_timeout(wait), Ok(vec![Power::Suspend, Power::TurnOff]));
        assert!(asked.lock().unwrap().is_empty(), "asking what is possible does nothing");

        for what in [Power::Suspend, Power::TurnOff] {
            assert_eq!(run(what, &ctx).recv_timeout(wait), Ok(Ok(())));
        }
        assert_eq!(*asked.lock().unwrap(), [("Suspend", false), ("PowerOff", false)]);
        assert_eq!(run(Power::Restart, &ctx).recv_timeout(wait), Ok(Err("Operation inhibited by a backup".into())));

        // A computer without the hardware for it.
        let manager = rt.block_on(bus.object_server().interface::<_, Manager>(PATH)).unwrap();
        rt.block_on(manager.get_mut()).suspend = "na";
        assert_eq!(possible(&ctx).recv_timeout(wait), Ok(vec![Power::TurnOff]));
    }
}
