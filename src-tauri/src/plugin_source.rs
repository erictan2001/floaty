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
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::AppHandle;

/// How long one fetch may take, from the request to the last byte of the answer.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// The most a source may answer with.
const MAX_BODY: usize = 512 * 1024;

/// What the last attempt at one source produced, and when it was made.
struct Attempt {
    at: Instant,
    outcome: Result<String, String>,
}

// shortcut: the cache lives in memory, so a restart fetches again; upgrade when restarts must not refetch: keep the last result and its time in the record's data
static ATTEMPTS: Mutex<Option<HashMap<(String, String), Attempt>>> = Mutex::new(None);

/// The text of a plugin's declared source, fetched at most once per its cadence.
///
/// Every call within the cadence gets the same answer: the text of the last attempt, or its
/// error. A failed attempt counts as an attempt, so a source that is down is not hammered.
// shortcut: URLs are fixed in the manifest, so the page cannot pick a destination or send input; upgrade when a plugin needs runtime input: numeric fields, range-checked and shown at approval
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
    if let Some(answer) = claim(&key, cadence) {
        return answer;
    }
    let outcome = fetch(&app, &kind, &name, &source.url).await;
    record(&key, outcome.clone());
    outcome
}

/// Either the answer this source gave within its cadence (`Some`), or the claim on the next
/// attempt (`None`). Holding the claim is what keeps two calls at once from fetching twice.
fn claim(key: &(String, String), cadence: Duration) -> Option<Result<String, String>> {
    let mut guard = ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    match map.get_mut(key) {
        Some(attempt) if attempt.at.elapsed() < cadence => Some(attempt.outcome.clone()),
        Some(attempt) => {
            attempt.at = Instant::now();
            None
        }
        None => {
            map.insert(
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

fn record(key: &(String, String), outcome: Result<String, String>) {
    let mut guard = ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(attempt) = guard.as_mut().and_then(|map| map.get_mut(key)) {
        attempt.outcome = outcome;
    }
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
    let client = client_for(&host, resolved[0], port)?;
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

/// The client a source is fetched with, pinned to the address the host resolved to.
fn client_for(host: &str, addr: IpAddr, port: u16) -> Result<reqwest::Client, String> {
    // The updater installs this only when it checks for updates, and a source may be fetched first.
    let _ = rustls::crypto::ring::default_provider().install_default();
    // shortcut: GET only, no headers, no key; upgrade when a source needs a key: the Windows credential store, with headers set in Rust only
    reqwest::Client::builder()
        .https_only(true)
        .timeout(FETCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Floaty/", env!("CARGO_PKG_VERSION")))
        .resolve(host, SocketAddr::new(addr, port))
        .build()
        .map_err(|e| e.to_string())
}

/// Whether an address belongs to the internet. A source must not be aimed at this machine, its
/// own network, or a cloud metadata endpoint, so those are refused.
// shortcut: private and loopback addresses are refused, so LAN sources are unreachable; upgrade when a plugin must reach the local network: a separate approval line for it
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            !(v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_link_local()
                || a == 0
                || a == 10
                || (a == 100 && (64..=127).contains(&b))
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80)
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
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "::",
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
        let built = client_for("example.com", "93.184.216.34".parse().unwrap(), 443);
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
