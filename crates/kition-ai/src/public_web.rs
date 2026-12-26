//! A GET that reaches the public web only: never loopback, private or link-local addresses, so
//! that what a page, a model or a kit names cannot steer Kition into its own API or the person's
//! network. Redirects are followed by hand to check every hop.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header;
use url::Url;

const MAX_REDIRECTS: usize = 5;
pub const LOCAL_ADDRESSES: &str = "local network addresses are not allowed";
pub const NOT_HTTP: &str = "only http/https URLs are supported";
pub const INVALID_URL: &str = "invalid URL";

/// The client for [`get_public`]: it leaves the redirects to it, and connects to the addresses
/// that [`check_public_url`] saw.
pub static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .dns_resolver(Arc::new(Checked))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_default()
});

/// The public addresses each name had when it was last checked.
static CHECKED: LazyLock<Mutex<HashMap<String, Vec<SocketAddr>>>> = LazyLock::new(Mutex::default);

/// Answers a name with the addresses that were checked: looked up again for the connection, it
/// could name an address of the local network. Only a proxy's own name is looked up here.
struct Checked;

impl Resolve for Checked {
    fn resolve(&self, name: Name) -> Resolving {
        let checked = CHECKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name.as_str())
            .cloned();
        Box::pin(async move {
            let addresses = match checked {
                Some(addresses) => addresses,
                None => tokio::net::lookup_host((name.as_str(), 0)).await?.collect(),
            };
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

/// Whether `ip` is an address of the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || a >= 224)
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

/// Rejects URLs that are not http(s) or that resolve to a non-public
/// address.
pub async fn check_public_url(url: &Url) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(NOT_HTTP.into());
    }
    let host = url.host_str().ok_or(INVALID_URL)?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") || host.to_lowercase().ends_with(".localhost") {
        return Err(LOCAL_ADDRESSES.into());
    }
    let public = match host.parse::<IpAddr>() {
        Ok(ip) => is_public(ip),
        Err(_) => {
            let addresses: Vec<IpAddr> = tokio::net::lookup_host((host, 0))
                .await
                .map_err(|_| format!("could not resolve {host}"))?
                .map(|addr| addr.ip())
                .collect();
            let public = resolves_public(host, &addresses);
            if public {
                let addresses = addresses.into_iter().map(|ip| (ip, 0).into()).collect();
                CHECKED
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(host.to_owned(), addresses);
            }
            public
        }
    };
    if !public {
        return Err(LOCAL_ADDRESSES.into());
    }
    Ok(())
}

/// Whether the name `host`, looked up as `addresses`, is a public site.
pub fn resolves_public(host: &str, addresses: &[IpAddr]) -> bool {
    !addresses.is_empty()
        && addresses
            .iter()
            .all(|ip| is_public(*ip) || (is_stand_in(*ip) && !is_local_name(host)))
}

/// Whether `ip` is of 198.18.0.0/15, no network's own addresses: a proxy on this computer answers
/// every name with one of them and looks up the real address itself.
fn is_stand_in(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => matches!(v4.octets(), [198, 18 | 19, ..]),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .is_some_and(|v4| is_stand_in(IpAddr::V4(v4))),
    }
}

/// Whether only the local network knows the name `host`.
fn is_local_name(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_lowercase();
    !host.contains('.')
        || [".local", ".localdomain", ".lan", ".internal", ".home.arpa"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

pub struct Fetched {
    pub url: Url,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// GETs a public URL with [`CLIENT`], following up to five checked redirects.
pub async fn get_public(
    http: &reqwest::Client,
    raw: &str,
    accept: &str,
    user_agent: &str,
    timeout: Duration,
    max_bytes: usize,
) -> Result<Fetched, String> {
    let mut url = Url::parse(raw.trim()).map_err(|_| INVALID_URL.to_owned())?;
    for _ in 0..=MAX_REDIRECTS {
        check_public_url(&url).await?;
        let response = http
            .get(url.clone())
            .header(header::ACCEPT, accept)
            .header(header::USER_AGENT, user_agent)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| format!("request failed: {}", error.without_url()))?;
        let status = response.status();
        if status.is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or("redirect without a location")?;
            url = url
                .join(location)
                .map_err(|_| "invalid redirect".to_owned())?;
            continue;
        }
        if status.as_u16() >= 400 {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut body = Vec::new();
        let mut response = response;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "failed to read response".to_owned())?
        {
            let room = max_bytes.saturating_sub(body.len());
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if room <= chunk.len() {
                break;
            }
        }
        return Ok(Fetched {
            url,
            content_type,
            body,
        });
    }
    Err("too many redirects".into())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use super::*;

    #[tokio::test]
    async fn a_connection_goes_to_the_address_that_was_checked() {
        let server =
            std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|err| panic!("{err}"));
        let address = server.local_addr().unwrap_or_else(|err| panic!("{err}"));
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.read(&mut [0; 1024]);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");
            }
        });
        // No name server knows the name, so an answer comes from the address noted for it.
        let host = "checked.invalid";
        CHECKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(host.to_owned(), vec![(address.ip(), 0).into()]);
        let response = CLIENT
            .get(format!("http://{host}:{}/", address.port()))
            .send()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(response.status(), 200);
    }
}
