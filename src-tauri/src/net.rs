//! Choosing the kind of internet address yt-dlp connects to.
//!
//! Many networks hand out IPv6 addresses that lead nowhere. Browsers try
//! IPv4 and IPv6 side by side and never notice; yt-dlp tries one address
//! after the other, IPv6 first, and waits for each to time out. YouTube has
//! eight of them, so one lookup could sit silent for minutes. Where IPv4
//! answers, yt-dlp is therefore told to use only that.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Url;
use tokio::net::TcpStream;

/// How long one IPv4 address gets to answer.
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
/// How many addresses are tried before giving up on IPv4.
const ATTEMPTS: usize = 2;
/// How long an answer counts. The PC may move to another network.
const REMEMBERED: Duration = Duration::from_secs(5 * 60);

/// When IPv4 was last seen to work.
static LAST_ANSWER: Mutex<Option<Instant>> = Mutex::new(None);

fn answered_lately() -> bool {
    LAST_ANSWER.lock().ok().and_then(|last| *last).is_some_and(|at| at.elapsed() < REMEMBERED)
}

/// The IPv4 addresses among those found for a site, the first few only.
fn ipv4_only(addresses: impl Iterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    addresses.filter(SocketAddr::is_ipv4).take(ATTEMPTS).collect()
}

/// Can the site of this link be reached over IPv4? When it cannot, or when
/// that is not known, yt-dlp is left to find its own way.
pub async fn ipv4_works(url: &str) -> bool {
    let Ok(link) = Url::parse(url) else {
        return false;
    };
    let (Some(host), Some(port)) = (link.host_str(), link.port_or_known_default()) else {
        return false;
    };
    let found = tokio::time::timeout(CONNECT_LIMIT, tokio::net::lookup_host((host, port))).await;
    let Ok(Ok(found)) = found else {
        return false;
    };
    // Looked up every time: a site with no IPv4 address must not be forced to it.
    let addresses = ipv4_only(found);
    if addresses.is_empty() {
        return false;
    }
    if answered_lately() {
        return true;
    }
    for address in addresses {
        if let Ok(Ok(_)) = tokio::time::timeout(CONNECT_LIMIT, TcpStream::connect(address)).await {
            if let Ok(mut last) = LAST_ANSWER.lock() {
                *last = Some(Instant::now());
            }
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn works(url: &str) -> bool {
        tauri::async_runtime::block_on(ipv4_works(url))
    }

    #[test]
    fn only_ipv4_addresses_are_tried_and_only_a_few() {
        let found = ["[2001:db8::1]:443", "192.0.2.1:443", "[2001:db8::2]:443", "192.0.2.2:443", "192.0.2.3:443"]
            .map(|a| a.parse::<SocketAddr>().expect("an address"));
        let kept: Vec<String> = ipv4_only(found.into_iter()).iter().map(ToString::to_string).collect();
        assert_eq!(kept, ["192.0.2.1:443", "192.0.2.2:443"]);
    }

    #[test]
    fn a_site_that_answers_over_ipv4_is_recognised() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = server.local_addr().expect("its address").port();
        assert!(works(&format!("http://127.0.0.1:{port}/video")));
    }

    /// Even while an earlier answer is still remembered.
    #[test]
    fn a_site_without_ipv4_is_never_forced_to_it() {
        assert!(!works("http://[::1]:9/video"));
        assert!(!works("not a link"));
    }
}
