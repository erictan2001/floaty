//! Plugin sources: the outside addresses a plugin declared in `plugin.json`, fetched by Floaty
//! on the plugin's behalf.
//!
//! This is how a plugin reaches the internet. The page never supplies an address:
//! `floaty_source` takes a source's *name*, and the address comes from the approved manifest.
//! The rules that keep a fetch to a public HTTPS host are here; the rules that keep a plugin
//! from changing its address are the manifest's (`plugins::read_plugin`).

use crate::*;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tokio::sync::watch;

/// How long one fetch may take, from the request to the last byte of the answer.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// The most a source may answer with.
const MAX_BODY: usize = 512 * 1024;

/// What the last attempt at one source produced, and when it was made.
struct Attempt {
    at: Instant,
    outcome: Result<String, String>,
}

type Key = (String, String);

type FetchOutcome = Result<String, String>;

#[derive(Default)]
struct SourceCache {
    attempts: HashMap<Key, Attempt>,
    in_flight: HashMap<Key, watch::Receiver<Option<FetchOutcome>>>,
}

// shortcut: the cache lives in memory, so a restart fetches again; upgrade when restarts must not refetch: keep the last result and its time in the record's data
static SOURCE_CACHE: LazyLock<Mutex<SourceCache>> =
    LazyLock::new(|| Mutex::new(SourceCache::default()));

/// Drop cached source responses for one plugin (called on install/replace/uninstall).
pub(crate) fn invalidate(kind: &str) {
    let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.attempts.retain(|(k, _), _| k != kind);
}

/// Drop all cached source responses (called on plugin folder rescan).
pub(crate) fn invalidate_all() {
    let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.attempts.clear();
}

/// The text of a plugin's declared source, fetched at most once per its cadence.
///
/// Every call within the cadence gets the same answer: the text of the last attempt, or its
/// error. A failed attempt counts as an attempt, so a source that is down is not hammered.
/// Concurrent callers for the same source share the active fetch instead of failing immediately.
#[tauri::command]
pub(crate) async fn floaty_source(
    kind: String,
    name: String,
    app: AppHandle,
) -> Result<String, String> {
    if !plugins::is_plugin_folder_name(&kind) {
        return Err(format!("'{kind}' is not a plugin"));
    }
    let dir = plugins_dir(&app).join(&kind);
    let settings = load_settings(&app);
    if settings.disabled.iter().any(|d| d == &kind) {
        return Err(format!("{kind} is turned off"));
    }
    if !plugin_approved(&settings, &dir, &kind) {
        return Err(format!("{kind} is not approved"));
    }
    let manifest = plugins::read_plugin(&dir)?;
    if manifest.api_version < 3 {
        return Err("api.source needs \"apiVersion\": 3 in plugin.json".into());
    }
    let source = manifest
        .sources
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("{kind} declares no source named {name}"))?;

    let key = (kind.clone(), name.clone());
    let cadence = Duration::from_secs(source.every_secs);
    match acquire(&key, cadence) {
        Acquire::Cached(answer) => answer,
        Acquire::Wait(mut rx) => {
            while rx.borrow_and_update().is_none() {
                if rx.changed().await.is_err() {
                    return Err("the active fetch did not report a result".into());
                }
            }
            rx.borrow()
                .clone()
                .unwrap_or_else(|| Err("the active fetch did not report a result".into()))
        }
        Acquire::Leader(tx) => {
            struct InFlightGuard {
                key: Key,
                tx: Option<watch::Sender<Option<Result<String, String>>>>,
            }
            impl Drop for InFlightGuard {
                fn drop(&mut self) {
                    if let Some(tx) = self.tx.take() {
                        SOURCE_CACHE
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .in_flight
                            .remove(&self.key);
                        let _ = tx.send(Some(Err("source fetch cancelled".into())));
                    }
                }
            }
            let mut guard = InFlightGuard {
                key: key.clone(),
                tx: Some(tx),
            };
            let outcome = fetch(&app, &kind, &name, &source.url).await;
            if let Some(tx) = guard.tx.take() {
                finish_leader(&key, &tx, outcome.clone());
            }
            outcome
        }
    }
}

enum Acquire {
    Cached(Result<String, String>),
    Wait(watch::Receiver<Option<Result<String, String>>>),
    Leader(watch::Sender<Option<Result<String, String>>>),
}

fn acquire(key: &Key, cadence: Duration) -> Acquire {
    let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(attempt) = cache.attempts.get(key) {
        if attempt.at.elapsed() < cadence {
            return Acquire::Cached(attempt.outcome.clone());
        }
    }
    if let Some(rx) = cache.in_flight.get(key) {
        return Acquire::Wait(rx.clone());
    }
    let (tx, rx) = watch::channel(None);
    cache.in_flight.insert(key.clone(), rx);
    Acquire::Leader(tx)
}

fn finish_leader(
    key: &Key,
    tx: &watch::Sender<Option<Result<String, String>>>,
    outcome: Result<String, String>,
) {
    {
        let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.attempts.insert(
            key.clone(),
            Attempt {
                at: Instant::now(),
                outcome: outcome.clone(),
            },
        );
        cache.in_flight.remove(key);
    }
    let _ = tx.send(Some(outcome));
}

#[cfg(test)]
fn claim(key: &Key, cadence: Duration) -> Option<Result<String, String>> {
    let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match cache.attempts.get_mut(key) {
        Some(attempt) if attempt.at.elapsed() < cadence => Some(attempt.outcome.clone()),
        Some(attempt) => {
            attempt.at = Instant::now();
            None
        }
        None => {
            cache.attempts.insert(
                key.clone(),
                Attempt {
                    at: Instant::now(),
                    outcome: Err("no answer yet".into()),
                },
            );
            None
        }
    }
}

#[cfg(test)]
fn record(key: &Key, outcome: Result<String, String>) {
    let mut cache = SOURCE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.attempts.insert(
        key.clone(),
        Attempt {
            at: Instant::now(),
            outcome,
        },
    );
}

/// One attempt: resolve the host, refuse anything that is not public, then ask over HTTPS for
/// the address exactly as the manifest wrote it. Errors say what was refused, and why.
async fn fetch(app: &AppHandle, kind: &str, name: &str, url: &str) -> Result<String, String> {
    let parsed =
        reqwest::Url::parse(url).map_err(|e| format!("the declared address is not a URL: {e}"))?;
    let host = parsed
        .host_str()
        .ok_or("the declared address has no host")?
        .to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);
    let resolved: Vec<IpAddr> = {
        let lookup = host.clone();
        tauri::async_runtime::spawn_blocking(move || {
            (lookup.as_str(), port)
                .to_socket_addrs()
                .map(|addrs| addrs.map(|a| a.ip()).collect())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{host} did not resolve: {e}"))?
    };
    if resolved.is_empty() {
        return Err(format!("{host} resolved to no address"));
    }
    if let Some(private) = resolved.iter().find(|ip| !is_public(**ip)) {
        return Err(format!(
            "refused: {host} points at {private}, which is not the internet"
        ));
    }
    log_line(
        app,
        &format!("[net] {kind} {name} GET {host}{}", parsed.path()),
    );
    let addrs: Vec<SocketAddr> = resolved
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    let client = client_for(&host, &addrs)?;
    let mut answer = client
        .get(parsed)
        .send()
        .await
        .map_err(|e| format!("the request failed: {e}"))?;
    let status = answer.status();
    if !status.is_success() {
        return Err(format!("the source answered HTTP {}", status.as_u16()));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = answer
        .chunk()
        .await
        .map_err(|e| format!("reading the answer failed: {e}"))?
    {
        push_capped(&mut body, &chunk)?;
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// The client a source is fetched with, pinned to all verified public addresses the host resolved to.
fn client_for(host: &str, addrs: &[SocketAddr]) -> Result<reqwest::Client, String> {
    // The updater installs this only when it checks for updates, and a source may be fetched first.
    let _ = rustls::crypto::ring::default_provider().install_default();
    // shortcut: GET only, no headers, no key; upgrade when a source needs a key: the Windows credential store, with headers set in Rust only
    reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .timeout(FETCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Floaty/", env!("CARGO_PKG_VERSION")))
        .resolve_to_addrs(host, addrs)
        .build()
        .map_err(|e| e.to_string())
}

/// Whether an address belongs to the internet. A source must not be aimed at this machine, its
/// own network, or a cloud metadata endpoint, so those are refused.
// shortcut: private and loopback addresses are refused, so LAN sources are unreachable; upgrade when a plugin must reach the local network: a separate approval line for it
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local()
                || a == 0
                || a == 10
                || (a == 100 && (64..=127).contains(&b))
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 192 && b == 88 && c == 99)
                || (a == 192 && b == 168)
                || (a == 198 && (b == 18 || b == 19))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 224)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            // IPv4-compatible (::/96)
            if seg[0..6] == [0; 6] {
                let v4 = std::net::Ipv4Addr::new(
                    (seg[6] >> 8) as u8,
                    seg[6] as u8,
                    (seg[7] >> 8) as u8,
                    seg[7] as u8,
                );
                return !v6.is_loopback() && !v6.is_unspecified() && is_public(IpAddr::V4(v4));
            }
            // NAT64 well-known & local-use (64:ff9b::/96, 64:ff9b:1::/48)
            if (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6] == [0; 4])
                || (seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2] == 0x0001)
            {
                return false;
            }
            let first = seg[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0) // 100::/64 discard
                || (first == 0x2001 && seg[1] == 0x0000) // Teredo 2001::/32
                || (first == 0x2001 && seg[1] == 0x0002 && seg[2] == 0x0000) // Benchmarking 2001:2::/48
                || (first == 0x2001 && seg[1] == 0x0db8) // Documentation 2001:db8::/32
                || first == 0x2002 // 6to4 2002::/16
                || (first & 0xfe00) == 0xfc00 // ULA fc00::/7
                || (first & 0xffc0) == 0xfe80 // Link-local fe80::/10
                || (first & 0xffc0) == 0xfec0) // Site-local fec0::/10
        }
    }
}

/// Add one piece of an answer to the body, refusing to go past the cap.
fn push_capped(body: &mut Vec<u8>, chunk: &[u8]) -> Result<(), String> {
    if body.len() + chunk.len() > MAX_BODY {
        return Err(format!("the answer is larger than {} KiB", MAX_BODY / 1024));
    }
    body.extend_from_slice(chunk);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_are_fetched() {
        for ip in [
            "8.8.8.8",
            "140.82.112.5",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip} should be public");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.1.1",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "::127.0.0.1",
            "64:ff9b::10.0.0.1",
            "2002:7f00:0001::1",
            "2001:db8::1",
            "100::1",
            "fec0::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip} should be refused");
        }
    }

    #[test]
    fn a_client_can_be_built() {
        let addr: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let built = client_for("example.com", &[addr]);
        assert!(built.is_ok(), "{}", built.unwrap_err());
    }

    #[test]
    fn an_answer_stops_at_the_cap() {
        let mut body = Vec::new();
        push_capped(&mut body, &vec![0u8; MAX_BODY]).unwrap();
        assert!(push_capped(&mut body, &[0u8]).is_err());
        assert_eq!(body.len(), MAX_BODY);
    }

    #[test]
    fn a_source_is_attempted_once_per_cadence_whatever_the_outcome() {
        let key = ("zen-test".to_string(), "status".to_string());
        assert!(claim(&key, Duration::from_secs(3600)).is_none());
        record(&key, Err("the source answered HTTP 503".into()));
        assert_eq!(
            claim(&key, Duration::from_secs(3600)),
            Some(Err("the source answered HTTP 503".into()))
        );
    }
}
