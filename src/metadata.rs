use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use scraper::{Html, Selector};
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock};
use url::Url;

use crate::url_extractor::{is_excluded_ip, is_excluded_url};

const MAX_HTML_BYTES: usize = 2 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

struct SafeDnsResolver;

impl Resolve for SafeDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
                .collect();

            if addrs.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::AddrNotAvailable,
                    format!("DNS returned no addresses for {}", host),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }

            if let Some(bad) = addrs.iter().find(|addr| is_excluded_ip(addr.ip())) {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("Resolved excluded IP {} for {}", bad.ip(), host),
                )) as Box<dyn std::error::Error + Send + Sync>);
            }

            let iter: Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        if is_excluded_url(attempt.url().as_str()) {
            let blocked = attempt.url().to_string();
            return attempt.error(format!("redirect to excluded URL: {}", blocked));
        }
        attempt.follow()
    })
}

static FETCH_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent("PubkyWebIndex/0.1 (+https://pubky.app)")
        .timeout(std::time::Duration::from_secs(15))
        .redirect(redirect_policy())
        .dns_resolver(Arc::new(SafeDnsResolver))
        .build()
        .expect("failed to build shared HTTP fetch client")
});

#[derive(Debug, Clone)]
pub struct PageMetadata {
    pub url: String,
    pub canonical_url: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub image_url: Option<String>,
    pub site_name: Option<String>,
    pub language: Option<String>,
}

impl PageMetadata {
    pub fn effective_url(&self) -> &str {
        self.canonical_url.as_deref().unwrap_or(&self.url)
    }

    pub fn to_post_content(&self) -> String {
        let title = self.title.as_deref().unwrap_or_default();
        let desc = self.description.as_deref().unwrap_or_default();

        if desc.is_empty() {
            title.to_string()
        } else {
            format!("{}\n\n{}", title, desc)
        }
    }

    pub fn is_usable(&self) -> bool {
        self.title.as_ref().is_some_and(|t| !t.is_empty())
    }
}

pub fn extract_metadata(html: &str, source_url: &str) -> PageMetadata {
    let document = Html::parse_document(html);

    let og_title = select_meta_property(&document, "og:title");
    let og_description = select_meta_property(&document, "og:description");
    let og_image = select_meta_property(&document, "og:image");
    let og_site_name = select_meta_property(&document, "og:site_name");
    let og_url = select_meta_property(&document, "og:url");
    let og_locale = select_meta_property(&document, "og:locale");

    let html_title = select_title(&document);
    let meta_description = select_meta_name(&document, "description");
    let html_lang = select_html_lang(&document);
    let canonical = select_canonical(&document);

    let title = og_title.or(html_title);
    let description = og_description.or(meta_description);
    let image_url = og_image.and_then(|img| resolve_url(source_url, &img));
    let canonical_url = canonical
        .or(og_url)
        .and_then(|raw| resolve_url(source_url, &raw))
        .and_then(|resolved| normalize_url(&resolved))
        .filter(|candidate| !is_excluded_url(candidate));
    let language = og_locale.or(html_lang);

    PageMetadata {
        url: source_url.to_string(),
        canonical_url,
        title,
        description,
        image_url,
        site_name: og_site_name,
        language,
    }
}

pub async fn fetch_and_extract(url: &str) -> anyhow::Result<PageMetadata> {
    if is_excluded_url(url) {
        anyhow::bail!("Excluded URL: {}", url);
    }

    let mut resp = FETCH_CLIENT.get(url).send().await?;

    let final_url = resp.url().to_string();
    if is_excluded_url(&final_url) {
        anyhow::bail!("Redirected to excluded URL: {}", final_url);
    }

    if !resp.status().is_success() {
        anyhow::bail!("HTTP {} for {}", resp.status(), url);
    }

    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if !content_type.contains("text/html") {
        anyhow::bail!("Not HTML: {} for {}", content_type, url);
    }

    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        let remaining = MAX_HTML_BYTES.saturating_sub(body.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        body.extend_from_slice(&chunk[..take]);
        if body.len() >= MAX_HTML_BYTES {
            break;
        }
    }

    let html = String::from_utf8_lossy(&body);
    let effective_source = normalize_url(&final_url).unwrap_or_else(|| url.to_string());
    Ok(extract_metadata(&html, &effective_source))
}

fn select_meta_property(doc: &Html, property: &str) -> Option<String> {
    let selector =
        Selector::parse(&format!("meta[property=\"{}\"]", property)).ok()?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr("content"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn select_meta_name(doc: &Html, name: &str) -> Option<String> {
    let selector =
        Selector::parse(&format!("meta[name=\"{}\"]", name)).ok()?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr("content"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn select_title(doc: &Html) -> Option<String> {
    let selector = Selector::parse("title").ok()?;
    doc.select(&selector)
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
        .filter(|s| !s.is_empty())
}

fn select_html_lang(doc: &Html) -> Option<String> {
    let selector = Selector::parse("html").ok()?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr("lang"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn select_canonical(doc: &Html) -> Option<String> {
    let selector = Selector::parse("link[rel=\"canonical\"]").ok()?;
    doc.select(&selector)
        .next()
        .and_then(|el| el.value().attr("href"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_url(base: &str, relative: &str) -> Option<String> {
    if relative.starts_with("http://") || relative.starts_with("https://") {
        Some(relative.to_string())
    } else {
        Url::parse(base)
            .ok()
            .and_then(|base_url| base_url.join(relative).ok())
            .map(|u| u.to_string())
    }
}

pub fn normalize_url(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw).ok()?;

    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }

    parsed.set_fragment(None);

    let cleaned: String = parsed.to_string();
    let cleaned = cleaned.trim_end_matches('/');

    Some(cleaned.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_og_metadata() {
        let html = r#"
        <html lang="en">
        <head>
            <title>Fallback Title</title>
            <meta property="og:title" content="OG Title" />
            <meta property="og:description" content="OG Description" />
            <meta property="og:image" content="https://example.com/image.jpg" />
            <meta property="og:site_name" content="Example" />
        </head>
        <body></body>
        </html>
        "#;

        let meta = extract_metadata(html, "https://example.com/page");
        assert_eq!(meta.title.as_deref(), Some("OG Title"));
        assert_eq!(meta.description.as_deref(), Some("OG Description"));
        assert_eq!(
            meta.image_url.as_deref(),
            Some("https://example.com/image.jpg")
        );
        assert_eq!(meta.site_name.as_deref(), Some("Example"));
        assert!(meta.is_usable());
    }

    #[test]
    fn test_fallback_to_html_title() {
        let html = r#"
        <html>
        <head><title>HTML Title</title></head>
        <body></body>
        </html>
        "#;

        let meta = extract_metadata(html, "https://example.com");
        assert_eq!(meta.title.as_deref(), Some("HTML Title"));
        assert!(meta.is_usable());
    }

    #[test]
    fn test_normalize_url() {
        assert_eq!(
            normalize_url("https://example.com/page#section"),
            Some("https://example.com/page".to_string())
        );
        assert_eq!(
            normalize_url("https://example.com/page/"),
            Some("https://example.com/page".to_string())
        );
        assert_eq!(normalize_url("ftp://example.com"), None);
    }

    #[test]
    fn test_post_content_format() {
        let meta = PageMetadata {
            url: "https://example.com".to_string(),
            canonical_url: None,
            title: Some("Title".to_string()),
            description: Some("Description".to_string()),
            image_url: None,
            site_name: None,
            language: None,
        };

        assert_eq!(meta.to_post_content(), "Title\n\nDescription");
    }

    #[test]
    fn test_canonical_url_resolved_normalized_and_filtered() {
        let html = r#"
        <html>
        <head>
            <title>Canonical Test</title>
            <link rel="canonical" href="/canonical-path/#frag" />
        </head>
        </html>
        "#;
        let meta = extract_metadata(html, "https://example.com/raw?utm=1");
        assert_eq!(
            meta.canonical_url.as_deref(),
            Some("https://example.com/canonical-path")
        );

        let private_canonical = r#"
        <html>
        <head>
            <title>Private Canonical</title>
            <link rel="canonical" href="http://127.0.0.1/secret" />
        </head>
        </html>
        "#;
        let meta = extract_metadata(private_canonical, "https://example.com/raw");
        assert_eq!(meta.canonical_url, None);
        assert_eq!(meta.effective_url(), "https://example.com/raw");
    }

    #[tokio::test]
    async fn test_redirect_policy_blocks_excluded_destination_before_request() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_hits_clone = target_hits.clone();
        let target_task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = target_listener.accept().await {
                target_hits_clone.fetch_add(1, Ordering::SeqCst);
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
            }
        });

        let redirect_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redirect_port = redirect_listener.local_addr().unwrap().port();
        let redirect_task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = redirect_listener.accept().await {
                let mut buf = [0u8; 512];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/secret\r\nContent-Length: 0\r\n\r\n",
                    target_port
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = reqwest::Client::builder()
            .redirect(redirect_policy())
            .build()
            .unwrap();

        let err = client
            .get(format!("http://127.0.0.1:{}/start", redirect_port))
            .send()
            .await
            .expect_err("redirect to loopback must be blocked before following");
        assert!(
            err.to_string().contains("redirect to excluded URL")
                || format!("{:?}", err).contains("redirect to excluded URL"),
            "unexpected error: {:?}",
            err
        );
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);

        let _ = redirect_task.await;
        target_task.abort();
    }

    #[tokio::test]
    async fn test_safe_dns_resolver_rejects_loopback() {
        let resolver = SafeDnsResolver;
        let name: Name = "localhost".parse().unwrap();
        let res = resolver.resolve(name).await;
        assert!(res.is_err(), "localhost resolution must be rejected");
    }
}
