//! Image sources for the unified-parse `source` objects.
//!
//! `{"type": "base64", "data": ...}` accepts plain base64 or a `data:` URI;
//! `{"type": "url", "url": ...}` fetches an http(s) URL. Remote fetching is
//! opt-in and every redirect hop is re-validated against an SSRF guard that
//! rejects non-public addresses unless `ALLOW_PRIVATE_URLS` is set.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::time::Duration;

use base64::Engine;
use image::RgbImage;
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use url::Url;

use crate::error::{Error, Result};
use crate::input::decode_rgb;

const ALLOWED_SCHEMES: [&str; 2] = ["http", "https"];

fn source_error(message: impl Into<String>) -> Error {
    Error::value(message)
}

fn open_rgb(raw: &[u8]) -> Result<RgbImage> {
    decode_rgb(raw).map_err(|err| source_error(format!("cannot decode image: {err}")))
}

fn prefix_matches(ip: u128, prefix: u128, bits: u32) -> bool {
    let mask = if bits == 0 {
        0
    } else {
        u128::MAX << (128 - bits)
    };
    ip & mask == prefix & mask
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let value = u32::from(ip);
    let in_network = |network: [u8; 4], bits: u32| -> bool {
        let prefix = u32::from(Ipv4Addr::from(network));
        let mask = if bits == 0 {
            0
        } else {
            u32::MAX << (32 - bits)
        };
        value & mask == prefix & mask
    };
    // Python's IPv4Address._private_networks plus the 100.64/10 public-network
    // exclusion (`is_global`).
    if in_network([100, 64, 0, 0], 10) {
        return false;
    }
    !(in_network([0, 0, 0, 0], 8)
        || in_network([10, 0, 0, 0], 8)
        || in_network([127, 0, 0, 0], 8)
        || in_network([169, 254, 0, 0], 16)
        || in_network([172, 16, 0, 0], 12)
        || in_network([192, 0, 0, 0], 29)
        || in_network([192, 0, 0, 170], 31)
        || in_network([192, 0, 2, 0], 24)
        || in_network([192, 168, 0, 0], 16)
        || in_network([198, 18, 0, 0], 15)
        || in_network([198, 51, 100, 0], 24)
        || in_network([203, 0, 113, 0], 24)
        || in_network([240, 0, 0, 0], 4)
        || in_network([255, 255, 255, 255], 32))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let value = u128::from(ip);
    let prefix = |text: &str, bits: u32| -> bool {
        let Ok(parsed) = text.parse::<Ipv6Addr>() else {
            return false;
        };
        prefix_matches(value, u128::from(parsed), bits)
    };
    !(prefix("::1", 128)
        || prefix("::", 128)
        || prefix("::ffff:0:0", 96)
        || prefix("100::", 64)
        || prefix("2001::", 23)
        || prefix("2001:db8::", 32)
        || prefix("2001:10::", 28)
        || prefix("fc00::", 7)
        || prefix("fe80::", 10))
}

fn is_global(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn check_host(host: &str, allow_private: bool) -> Result<()> {
    if host.is_empty() {
        return Err(source_error("url has no host"));
    }
    if allow_private {
        return Ok(());
    }
    let infos = (host, 0)
        .to_socket_addrs()
        .map_err(|err| source_error(format!("cannot resolve host {host:?}: {err}")))?;
    for info in infos {
        let address = info.ip().to_string();
        let ip = info.ip();
        if !is_global(ip) {
            return Err(source_error(format!(
                "refusing to fetch non-public address {address}; set \
                 MINICPM_OCR_SERVER_ALLOW_PRIVATE_URLS=1 to allow intranet URLs"
            )));
        }
    }
    Ok(())
}

fn parse_url(current: &str) -> Result<Url> {
    Url::parse(current).map_err(|_| source_error("unsupported URL scheme: ''"))
}

fn validate_url(current: &str, allow_private: bool) -> Result<Url> {
    let parsed = parse_url(current)?;
    let scheme = parsed.scheme();
    if !ALLOWED_SCHEMES.contains(&scheme) {
        return Err(source_error(format!(
            "unsupported URL scheme: {}",
            crate::pyutil::repr_str(scheme)
        )));
    }
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    check_host(&host, allow_private)?;
    Ok(parsed)
}

/// Download `url` with a size cap and per-hop SSRF validation.
pub fn fetch_image_url(
    url: &str,
    max_bytes: usize,
    timeout: f64,
    allow_private: bool,
    max_redirects: usize,
) -> Result<Vec<u8>> {
    let client = Client::builder()
        .timeout(Duration::from_secs_f64(timeout.max(0.001)))
        .redirect(Policy::none())
        .build()
        .map_err(|err| source_error(format!("failed to build HTTP client: {err}")))?;
    let mut current = url.to_string();
    for _ in 0..=max_redirects {
        let parsed = validate_url(&current, allow_private)?;
        let response = client
            .get(parsed.clone())
            .send()
            .map_err(|err| source_error(format!("failed to fetch {current}: {err}")))?;
        let status = response.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(ToString::to_string);
            let Some(location) = location else {
                return Err(source_error(format!(
                    "HTTP {} without Location fetching {current}",
                    status.as_u16()
                )));
            };
            let joined = parsed
                .join(&location)
                .map_err(|err| source_error(format!("invalid redirect location: {err}")))?;
            current = joined.to_string();
            continue;
        }
        if status.as_u16() != 200 {
            return Err(source_error(format!(
                "HTTP {} fetching {current}",
                status.as_u16()
            )));
        }
        if let Some(declared) = response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            && let Ok(declared) = declared.trim().parse::<i64>()
            && declared > max_bytes as i64
        {
            return Err(source_error(format!(
                "remote image exceeds {max_bytes} bytes"
            )));
        }
        let mut buffer: Vec<u8> = Vec::new();
        let mut response = response;
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let read = response
                .read(&mut chunk)
                .map_err(|err| source_error(format!("failed to fetch {current}: {err}")))?;
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if buffer.len() > max_bytes {
                return Err(source_error(format!(
                    "remote image exceeds {max_bytes} bytes"
                )));
            }
        }
        if buffer.is_empty() {
            return Err(source_error(format!(
                "empty response body fetching {current}"
            )));
        }
        return Ok(buffer);
    }
    Err(source_error(format!("too many redirects fetching {url}")))
}

/// Decode a base64 payload (optionally a `data:` URI) into an RGB image.
pub fn decode_base64_image(payload: &str, max_bytes: usize) -> Result<RgbImage> {
    let raw_b64 = if payload.starts_with("data:") {
        match payload.split_once(',') {
            Some((_, rest)) => rest,
            None => return Err(source_error("invalid data URI")),
        }
    } else {
        payload
    };
    // Python's b64decode(validate=False) discards characters outside the
    // base64 alphabet before decoding.
    let filtered: String = raw_b64
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/' | '='))
        .collect();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(filtered.as_bytes())
        .map_err(|err| source_error(format!("invalid base64 image: {err}")))?;
    if raw.len() > max_bytes {
        return Err(source_error(format!("image exceeds {max_bytes} bytes")));
    }
    open_rgb(&raw)
}

/// Load an image from a base64 payload or an http(s)/data URL.
pub fn load_image_source(
    data: Option<&str>,
    url: Option<&str>,
    max_bytes: usize,
    timeout: f64,
    allow_private: bool,
    max_redirects: usize,
    allow_url: bool,
) -> Result<RgbImage> {
    if let Some(data) = data
        && !data.is_empty()
    {
        return decode_base64_image(data, max_bytes);
    }
    if let Some(url) = url
        && !url.is_empty()
    {
        if url.starts_with("data:") {
            return decode_base64_image(url, max_bytes);
        }
        if !allow_url {
            return Err(source_error(
                "URL sources are disabled; set MINICPM_OCR_SERVER_ALLOW_URL_FETCH=1",
            ));
        }
        let raw = fetch_image_url(url, max_bytes, timeout, allow_private, max_redirects)?;
        return open_rgb(&raw);
    }
    Err(source_error("image source requires base64 data or a url"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_are_rejected() {
        assert!(!is_public_v4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_public_v4(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_public_v4(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(is_public_v4(Ipv4Addr::new(8, 8, 8, 8)));
        assert!(!is_public_v4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(!is_public_v6("::1".parse().unwrap()));
        assert!(is_public_v6("2606:4700::1".parse().unwrap()));
    }

    #[test]
    fn data_uri_is_decoded() {
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([255, 0, 0]));
        let mut buffer = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut buffer, image::ImageFormat::Png)
            .unwrap();
        let payload = base64::engine::general_purpose::STANDARD.encode(buffer.into_inner());
        let decoded =
            decode_base64_image(&format!("data:image/png;base64,{payload}"), 1 << 20).unwrap();
        assert_eq!(decoded.dimensions(), (2, 2));
    }
}
