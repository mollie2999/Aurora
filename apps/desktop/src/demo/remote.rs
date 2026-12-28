//! Two more computers of the demo account, with invented downloads. What is
//! asked of them happens at once, and only here.

use client::Event;
use client::client_comm::{Ask, Pc, RemoteApp};
use model::AppId;

const GB: u64 = 1 << 30;

pub struct Pcs(Vec<Pc>);

impl Pcs {
    pub fn new(now: u64) -> Self {
        let idle = |name: &str| RemoteApp { name: name.into(), available: true, required: 9 * GB, queue: -1, ..Default::default() };
        let here = |name: &str| RemoteApp { installed: true, ..idle(name) };
        let living_room = [
            (440, RemoteApp { downloading: true, queue: 0, fetched: (5_400_000_000, 14_200_000_000), written: (5_100_000_000, 24_900_000_000), speed: 23_400_000, ..idle("Team Fortress 2") }),
            (1086940, RemoteApp { queue: 1, fetched: (0, 1_340_000_000), ..here("Baldur's Gate 3") }),
            (1245620, RemoteApp { fetched: (0, 412_000_000), scheduled: now + 86_400, ..here("ELDEN RING") }),
            (105600, RemoteApp { fetched: (0, 96_000_000), ..here("Terraria") }),
            (220, here("Half-Life 2")),
            (367520, here("Hollow Knight")),
            (400, RemoteApp { running: true, ..here("Portal") }),
            (730, RemoteApp { required: 61 * GB, ..idle("Counter-Strike 2") }),
        ];
        let deck = [(440, idle("Team Fortress 2")), (730, here("Counter-Strike 2")), (646570, here("Slay the Spire"))];
        let pc = |id, name: &str, apps: &[(AppId, RemoteApp)]| Pc { id, name: name.into(), apps: Some(apps.iter().cloned().collect()), error: None };
        Self(vec![pc(71, "LIVING-ROOM", &living_room), pc(72, "steamdeck", &deck)])
    }

    pub fn list(&self) -> Event {
        Event::RemotePcs(self.0.clone())
    }

    pub fn ask(&mut self, pc: u64, ask: Ask) -> [Event; 2] {
        for apps in self.0.iter_mut().filter(|p| p.id == pc).filter_map(|p| p.apps.as_mut()) {
            let mut change = |id: AppId, f: fn(&mut RemoteApp)| apps.get_mut(&id).into_iter().for_each(f);
            match ask {
                Ask::Install(id) => change(id, |a| (a.downloading, a.queue, a.fetched) = (true, 0, (0, a.required))),
                Ask::Uninstall(id) => change(id, |a| *a = RemoteApp { name: a.name.clone(), available: true, required: a.required, queue: -1, ..Default::default() }),
                Ask::Resume(id) => change(id, |a| (a.downloading, a.paused, a.queue) = (true, false, 0)),
                Ask::Pause(id) => change(id, |a| (a.downloading, a.paused) = (false, true)),
                Ask::Downloads(on) => apps.values_mut().filter(|a| if on { a.paused } else { a.downloading }).for_each(|a| (a.downloading, a.paused) = (on, !on)),
            }
        }
        [Event::RemotePcAsked { pc, ask, result: Ok(()) }, self.list()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client::client_comm::Doing;

    #[test]
    fn what_is_asked_happens() {
        let mut pcs = Pcs::new(0);
        let mut after = |ask, id| {
            let [_, Event::RemotePcs(list)] = pcs.ask(71, ask) else { panic!("no list") };
            list[0].apps.as_ref().unwrap()[&id].doing()
        };
        assert_eq!(after(Ask::Install(730), 730), Doing::Loading);
        assert_eq!(after(Ask::Downloads(false), 440), Doing::Paused);
        assert_eq!(after(Ask::Resume(440), 440), Doing::Loading);
        assert_eq!(after(Ask::Uninstall(220), 220), Doing::Absent);
    }
}
