//! The proxies given in the environment, the only ones our HTTP clients use.
//!
//! Pictures and trailers refuse answers from private addresses. Through a
//! proxy the peer of each answer is the proxy, often one on this computer, so
//! exactly these may have a private address. Where the proxy itself gets the
//! answer from can't be seen here.

use std::collections::HashSet;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{LazyLock, Mutex};

pub static PROXIES: LazyLock<Proxies> = LazyLock::new(|| {
    Proxies::new(["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"].iter().filter_map(|name| std::env::var(name).ok()))
});

#[derive(Default)]
pub struct Proxies {
    /// Host and port of each.
    given: Vec<(String, u16)>,
    /// Their addresses. Those of a name come in with each lookup.
    addrs: Mutex<HashSet<SocketAddr>>,
}

impl Proxies {
    pub fn new(vars: impl Iterator<Item = String>) -> Self {
        let given: Vec<(String, u16)> = vars
            .filter_map(|v| {
                let url = reqwest::Url::parse(&if v.contains("://") { v } else { format!("http://{v}") }).ok()?;
                Some((url.host_str()?.trim_matches(['[', ']']).to_string(), url.port_or_known_default()?))
            })
            .collect();
        let addrs = given.iter().filter_map(|(host, port)| Some(SocketAddr::new(host.parse().ok()?, *port))).collect();
        Self { given, addrs: Mutex::new(addrs) }
    }

    /// Look up the name of a proxy (blocking). `None`: no proxy is called `host`.
    pub fn resolve(&self, host: &str) -> Option<std::io::Result<Vec<SocketAddr>>> {
        let ports: Vec<u16> = self.given.iter().filter(|(name, _)| name.eq_ignore_ascii_case(host)).map(|(_, port)| *port).collect();
        if ports.is_empty() {
            return None;
        }
        Some((host, 0).to_socket_addrs().map(|found| {
            let found: Vec<SocketAddr> = found.collect();
            self.addrs.lock().unwrap().extend(found.iter().flat_map(|a| ports.iter().map(|port| SocketAddr::new(a.ip(), *port))));
            found
        }))
    }

    /// Whether an answer from `peer` came through one of these proxies.
    pub fn contains(&self, peer: SocketAddr) -> bool {
        self.addrs.lock().unwrap().contains(&peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxies(var: &str) -> Proxies {
        Proxies::new([var.to_string()].into_iter())
    }

    #[test]
    fn proxies_given_by_address() {
        for (var, addr) in [
            ("http://127.0.0.1:7890", "127.0.0.1:7890"),
            ("127.0.0.1:7890", "127.0.0.1:7890"),
            ("http://me:secret@[::1]:8080/", "[::1]:8080"),
            ("http://10.0.0.2", "10.0.0.2:80"),
        ] {
            let p = proxies(var);
            let addr: SocketAddr = addr.parse().unwrap();
            assert!(p.contains(addr), "{var}");
            assert!(!p.contains(SocketAddr::new(addr.ip(), 1)), "{var}: another port");
        }
        assert!(proxies("").given.is_empty());
    }

    #[test]
    fn proxies_given_by_name() {
        let p = proxies("http://LocalHost:7890");
        let local: SocketAddr = "127.0.0.1:7890".parse().unwrap();
        assert!(!p.contains(local), "not looked up yet");
        assert!(p.resolve("localhost").unwrap().unwrap().iter().all(|a| a.ip().is_loopback()));
        assert!(p.contains(local) && !p.contains("127.0.0.1:80".parse().unwrap()));
        // Any other name is no proxy, whatever it leads to.
        assert!(p.resolve("sub.localhost").is_none() && p.resolve("127.0.0.1").is_none());
    }
}
