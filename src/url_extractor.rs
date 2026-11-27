use regex::Regex;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;
use url::{Host, Url};

use crate::metadata::normalize_url;

static URL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"https?://[^\s<>\[\](){}|\\^`\x00-\x1f\x7f]+").unwrap()
});

/// Extracts and normalizes HTTP/HTTPS URLs from free text.
pub fn extract_urls(text: &str) -> Vec<String> {
    URL_REGEX
        .find_iter(text)
        .filter_map(|m| {
            let raw = m.as_str().trim_end_matches(|c: char| {
                matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'')
            });
            normalize_url(raw)
        })
        .filter(|url| !is_excluded_url(url))
        .collect()
}

pub fn is_excluded_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return true;
    };

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return true;
    }

    match parsed.host() {
        Some(Host::Domain(domain)) => is_excluded_domain(domain),
        Some(Host::Ipv4(ip)) => is_excluded_ipv4(ip),
        Some(Host::Ipv6(ip)) => is_excluded_ipv6(ip),
        None => true,
    }
}

pub fn is_excluded_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_excluded_ipv4(v4),
        IpAddr::V6(v6) => is_excluded_ipv6(v6),
    }
}

fn is_excluded_domain(domain: &str) -> bool {
    let host = domain.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') {
        return true;
    }

    host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
}

fn is_excluded_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
    let is_this_network = octets[0] == 0;

    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || is_cgnat
        || is_this_network
}

fn is_excluded_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped().or_else(|| ip.to_ipv4()) {
        return is_excluded_ipv4(v4);
    }

    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_single_url() {
        let text = "Check out https://example.com/article today!";
        let urls = extract_urls(text);
        assert_eq!(urls, vec!["https://example.com/article"]);
    }

    #[test]
    fn test_extract_multiple_urls() {
        let text = "Visit https://a.com and https://b.com for more.";
        let urls = extract_urls(text);
        assert_eq!(urls.len(), 2);
        assert!(urls.contains(&"https://a.com".to_string()));
        assert!(urls.contains(&"https://b.com".to_string()));
    }

    #[test]
    fn test_strip_trailing_punctuation() {
        let text = "See https://example.com/page.";
        let urls = extract_urls(text);
        assert_eq!(urls, vec!["https://example.com/page"]);
    }

    #[test]
    fn test_no_urls() {
        let text = "This has no links at all";
        let urls = extract_urls(text);
        assert!(urls.is_empty());
    }

    #[test]
    fn test_excludes_localhost() {
        let text = "Running at http://localhost:3000/test and http://api.localhost/v1";
        let urls = extract_urls(text);
        assert!(urls.is_empty());
    }

    #[test]
    fn test_excludes_private_ips() {
        let cases = [
            "http://10.0.0.1/admin",
            "http://192.168.1.1/admin",
            "http://172.16.0.1/panel",
            "http://172.20.10.2/panel",
            "http://172.31.255.254/panel",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/cgnat",
            "http://127.0.0.1:8080/health",
            "http://0.0.0.0:8080/",
            "http://[::1]:8080/health",
            "http://[fc00::1]/ula",
            "http://[fe80::1]/link",
            "http://[::ffff:10.0.0.1]/mapped",
            "http://intranet/docs",
            "http://printer.local/status",
            "http://service.internal/api",
        ];
        for url in cases {
            assert!(is_excluded_url(url), "expected excluded: {}", url);
        }
    }

    #[test]
    fn test_allows_public_urls_containing_numeric_or_localhost_substrings() {
        let cases = [
            "https://example.com/releases/v10.2.0",
            "https://github.com/org/repo/releases/tag/v1.10.0",
            "https://example.com/2026.10.01/notes",
            "https://example.com/docs?ref=localhost&ver=192.168.1",
            "https://172.32.0.1/public-page",
        ];
        for url in cases {
            assert!(!is_excluded_url(url), "expected allowed: {}", url);
            assert_eq!(extract_urls(&format!("See {}", url)), vec![url]);
        }
    }

    #[test]
    fn test_url_with_fragment_stripped() {
        let text = "See https://example.com/page#section for details";
        let urls = extract_urls(text);
        assert_eq!(urls, vec!["https://example.com/page"]);
    }
}
