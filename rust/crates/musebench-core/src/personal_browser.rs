//! Navigation boundary for the standalone Personal browser. The top-level
//! allowlist follows electron/personal-policy.mjs. Resource requests allow
//! public HTTPS hosts needed by provider CDNs, never local schemes or literal
//! private addresses. This does not resolve DNS or guarantee a host's IP.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const HOSTS: &[&str] = &[
    "muse.ai",
    "auth.muse.ai",
    "www.meta.ai",
    "meta.ai",
    "www.facebook.com",
    "www.instagram.com",
    "auth.meta.com",
    "auth.meta.ai",
];
const AUTH: &[&str] = &[
    "auth.muse.ai",
    "www.facebook.com",
    "www.instagram.com",
    "auth.meta.com",
    "auth.meta.ai",
];
struct Parsed {
    host: String,
    port: Option<u16>,
    ip: Option<IpAddr>,
}
fn parse(input: &str) -> Option<Parsed> {
    if input.len() > 16384
        || input.len() < 8
        || input
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = input.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) || !authority.is_ascii() {
        return None;
    }
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        let ip: Ipv6Addr = host.parse().ok()?;
        return Some(Parsed {
            host: ip.to_string(),
            port: match port {
                Some(v) => Some(parse_port(v)?),
                None => None,
            },
            ip: Some(IpAddr::V6(ip)),
        });
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        Some(v) => Some(parse_port(v)?),
        None => None,
    };
    let host = host.to_ascii_lowercase();
    if host.len() > 253 || host.is_empty() || host.ends_with('.') {
        return None;
    }
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Some(Parsed {
            host,
            port,
            ip: Some(IpAddr::V4(ip)),
        });
    }
    if !host.contains('.')
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    // WHATWG browsers accept shortened, octal and hexadecimal IPv4 forms;
    // reject numeric final labels and hex-looking labels instead of guessing.
    let last = host.rsplit('.').next()?;
    if last.bytes().all(|b| b.is_ascii_digit())
        || last.starts_with("0x") && last[2..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(Parsed {
        host,
        port,
        ip: None,
    })
}
fn parse_port(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = s.parse::<u16>().ok()?;
    (n != 0).then_some(n)
}
fn public4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || a == 169 && b == 254
        || a == 172 && (16..=31).contains(&b)
        || a == 192 && b == 168
        || a == 100 && (64..=127).contains(&b)
        || a == 192 && b == 0 && (c == 0 || c == 2)
        || a == 198 && (b == 18 || b == 19 || b == 51 && c == 100)
        || a == 203 && b == 0 && c == 113)
}
fn public6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Only globally routed unicast; reject documentation and embedded IPv4.
    s[0] & 0xe000 == 0x2000 && !(s[0] == 0x2001 && s[1] == 0x0db8) && ip.to_ipv4_mapped().is_none()
}
fn allowed_host(parsed: &Parsed, account: bool) -> bool {
    parsed.ip.is_none()
        && parsed.port.is_none_or(|p| p == 443)
        && (HOSTS.contains(&parsed.host.as_str())
            || account && parsed.host == "accountscenter.meta.com")
}
pub fn allowed_navigation(url: &str, account: bool) -> bool {
    parse(url).is_some_and(|p| allowed_host(&p, account))
}
pub fn allowed_popup(target: &str, opener: &str) -> bool {
    allowed_navigation(opener, true)
        && (target == "about:blank" || allowed_navigation(target, true))
}
pub fn is_authentication(url: &str) -> bool {
    parse(url).is_some_and(|p| allowed_host(&p, false) && AUTH.contains(&p.host.as_str()))
}
pub fn display_origin(url: &str) -> Option<String> {
    let p = parse(url)?;
    allowed_host(&p, true).then(|| format!("https://{}", p.host))
}
pub fn allows_resource(url: &str) -> bool {
    let Some(p) = parse(url) else { return false };
    if p.port.is_some_and(|n| n != 443) {
        return false;
    }
    match p.ip {
        Some(IpAddr::V4(ip)) => public4(ip),
        Some(IpAddr::V6(ip)) => public6(ip),
        None => !["localhost", "local", "internal", "test", "invalid"]
            .iter()
            .any(|suffix| p.host == *suffix || p.host.ends_with(&format!(".{suffix}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_navigation_and_account_policy() {
        for url in [
            "https://muse.ai/",
            "https://auth.muse.ai/",
            "https://www.meta.ai/",
            "https://meta.ai/",
            "https://www.facebook.com/",
            "https://www.instagram.com/",
            "https://auth.meta.com/",
            "https://auth.meta.ai/",
        ] {
            assert!(allowed_navigation(url, false), "{url}");
        }
        assert!(allowed_navigation("https://accountscenter.meta.com/", true));
        assert!(!allowed_navigation(
            "https://accountscenter.meta.com/",
            false
        ));
        assert!(allowed_navigation("HTTPS://MUSE.AI:443/thread/a", false));
        for url in [
            "http://muse.ai/",
            "https://muse.ai:444/",
            "https://muse.ai.evil.invalid/",
            "https://user@muse.ai/",
            "https://muse.ai\\@evil.invalid/",
            "https://muse.ai./",
        ] {
            assert!(!allowed_navigation(url, true), "{url}");
        }
        assert!(allowed_popup("about:blank", "https://www.meta.ai/"));
        assert!(!allowed_popup("about:blank", "https://evil.invalid/"));
        assert!(is_authentication("https://auth.muse.ai/"));
        assert!(!is_authentication("https://accountscenter.meta.com/"));
        assert_eq!(
            display_origin("https://www.meta.ai:443/path?q=x").as_deref(),
            Some("https://www.meta.ai")
        );
    }
    #[test]
    fn resource_policy_rejects_local_and_ambiguous_hosts() {
        for url in [
            "https://cdn.example.com/a.js",
            "https://8.8.8.8/x",
            "https://[2606:4700:4700::1111]/x",
        ] {
            assert!(allows_resource(url), "{url}");
        }
        for url in [
            "http://cdn.example.com/",
            "file:///etc/passwd",
            "data:text/plain,x",
            "https://localhost/",
            "https://127.0.0.1/",
            "https://127.1/",
            "https://0x7f000001/",
            "https://10.1.2.3/",
            "https://[::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://cdn.example.com:8443/",
            "https://u@cdn.example.com/",
            "https://a.local/",
        ] {
            assert!(!allows_resource(url), "{url}");
        }
    }
}
