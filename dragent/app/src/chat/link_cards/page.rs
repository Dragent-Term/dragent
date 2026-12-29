//! What a web link's card shows: the page's title, description and picture,
//! read from its meeting tags. Fetched only when the pointer rests on the
//! link, off the interface thread, with the same refusal of local addresses
//! the chat pictures use — checked address by address, rechecked after
//! every redirect. The picture itself loads under the person's web-picture
//! choice, at draw time.

use std::io::Read as _;
use std::net::ToSocketAddrs as _;
use std::time::Duration;

use url::Url;

/// Most HTML a card reads.
pub const MAX_HTML_BYTES: usize = 512 * 1024;
/// How long a page fetch may take, whole.
pub const FETCH_TIME: Duration = Duration::from_secs(5);

/// A web page as its card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageInfo {
    /// The address as linked.
    pub url: String,
    /// Where it landed after redirects.
    pub final_url: String,
    /// The site, as the picture choice names it (`host` or `host:port`).
    pub site: String,
    pub title: String,
    pub description: String,
    /// The page's picture, absolute, when it offered one.
    pub image: Option<String>,
}

/// Refuse a host that points anywhere local. The connection is made to
/// these very addresses, so a site cannot pass the check and then point
/// somewhere else.
fn public_addresses(netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use crate::chat::media::source::is_local_ip;
    let found: Vec<_> = netloc.to_socket_addrs()?.collect();
    match found.iter().any(|addr| is_local_ip(addr.ip())) {
        true => Err(std::io::Error::other("on the local network")),
        false => Ok(found),
    }
}

/// Fetch `raw` and read its card (blocking; background only).
pub fn fetch_page(raw: &str) -> Result<PageInfo, String> {
    #[cfg(target_family = "wasm")]
    {
        let _ = raw;
        Err("Web pages can't load here".into())
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use crate::chat::media::source::refuse_if_local;
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(FETCH_TIME)
            .timeout_read(FETCH_TIME)
            .timeout(FETCH_TIME)
            .redirects(0) // every hop is checked below
            .resolver(public_addresses)
            .build();
        let mut url = crate::chat::media::check_web_url(raw).map_err(|e| e.message())?;
        for _ in 0..=5 {
            let host = url.host_str().expect("checked above").to_string();
            let port = url.port_or_known_default().unwrap_or(443);
            refuse_if_local(&host, port).map_err(|e| e.message())?;
            let request = agent
                .get(url.as_str())
                .set("Accept", "text/html,application/xhtml+xml")
                .set("User-Agent", "Dragent");
            let answer = match request.call() {
                Ok(response) if response.status() >= 300 => {
                    Err(ureq::Error::Status(response.status(), response))
                }
                answer => answer,
            };
            match answer {
                Ok(response) => {
                    let mut bytes = Vec::new();
                    response
                        .into_reader()
                        // What a card shows stands at the start of the page.
                        .take(MAX_HTML_BYTES as u64)
                        .read_to_end(&mut bytes)
                        .map_err(|_| "The page could not be read".to_string())?;
                    let html = String::from_utf8_lossy(&bytes);
                    let site = crate::chat::media::ImageSource::web(url.as_str())
                        .web_site()
                        .unwrap_or_else(|| host.clone());
                    let mut info = parse_page(&html, &url);
                    info.site = site;
                    info.url = raw.to_string();
                    info.final_url = url.to_string();
                    if info.title.is_empty() {
                        info.title = host.clone();
                    }
                    return Ok(info);
                }
                Err(ureq::Error::Status(code, response)) if (300..400).contains(&code) => {
                    let location = response
                        .header("Location")
                        .ok_or_else(|| "The page could not be read".to_string())?
                        .to_string();
                    url = url
                        .join(&location)
                        .map_err(|_| "That address is not valid".to_string())?;
                    if url.scheme() != "http" && url.scheme() != "https" {
                        return Err("Only web addresses can be shown".into());
                    }
                    continue;
                }
                Err(ureq::Error::Status(code, _)) => {
                    return Err(format!("The page could not be loaded ({code})"));
                }
                Err(_) => return Err("The page could not be loaded".into()),
            }
        }
        Err("That address redirects too many times".into())
    }
}

/// The card in `html`, read against `base` for relative addresses.
pub fn parse_page(html: &str, base: &Url) -> PageInfo {
    let lower = html.to_ascii_lowercase();
    let mut metas: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(start) = lower[at..].find("<meta") {
        let start = at + start;
        let Some(close) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start + 5..start + close];
        let attr = |name: &str| parse_attr(tag, name);
        let key = attr("property").or_else(|| attr("name"));
        if let (Some(key), Some(content)) = (key, attr("content")) {
            metas.push((key.to_ascii_lowercase(), content));
        }
        at = start + close + 1;
    }
    let pick = |keys: &[&str]| {
        keys.iter().find_map(|key| {
            metas
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, content)| cleaned(content))
        })
    };
    let title = pick(&["og:title", "twitter:title"])
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let open = lower.find("<title>")? + 7;
            let close = lower[open..].find("</title>")? + open;
            let text = cleaned(&html[open..close]);
            (!text.is_empty()).then_some(text)
        })
        .unwrap_or_default();
    let description =
        pick(&["og:description", "twitter:description", "description"]).unwrap_or_default();
    let image = pick(&["og:image", "twitter:image"]).and_then(|value| {
        let joined = base.join(&value).ok()?;
        matches!(joined.scheme(), "http" | "https").then(|| joined.to_string())
    });
    let site = crate::chat::media::ImageSource::web(base.as_str())
        .web_site()
        .unwrap_or_default();
    PageInfo {
        url: base.to_string(),
        final_url: base.to_string(),
        site,
        title,
        description: cap_words(&description, 400),
        image,
    }
}

/// One attribute's value in a tag's text, quoted or bare.
fn parse_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find(name) {
        let start = at + found;
        let before_ok = start == 0 || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
        let after_name = start + name.len();
        let rest = &tag[after_name..];
        if before_ok {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                if matches!(rest.chars().next(), Some('"') | Some('\'')) {
                    let quote = rest.chars().next().unwrap();
                    let inner = &rest[quote.len_utf8()..];
                    let end = inner.find(quote).unwrap_or(inner.len());
                    return Some(inner[..end].to_string());
                } else {
                    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
                    return Some(rest[..end].to_string());
                }
            }
        }
        at = start + name.len();
    }
    None
}

/// Entities decoded and whitespace heaped into single spaces.
fn cleaned(text: &str) -> String {
    let decoded = decode_entities(text);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap_words(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp + 1..];
        let Some(semi) = tail.find(';') else {
            out.push('&');
            rest = tail;
            continue;
        };
        let entity = &tail[..semi];
        let decoded: Option<String> = match entity {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            "nbsp" => Some(" ".into()),
            "rsquo" | "lsquo" => Some("’".into()),
            "ldquo" | "rdquo" => Some("”".into()),
            "hellip" => Some("…".into()),
            "mdash" => Some("—".into()),
            "ndash" => Some("–".into()),
            _ => {
                let code = if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    entity.strip_prefix('#').and_then(|n| n.parse().ok())
                };
                code.and_then(char::from_u32).map(|c| c.to_string())
            }
        };
        match decoded {
            Some(decoded) => out.push_str(&decoded),
            None => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_tags_read_as_a_card() {
        let html = "<html><head><title>Fallback &amp; title</title>\
            <meta property=\"og:title\" content=\"The &quot;real&quot; title\">\
            <meta name='description' content='A  page&rsquo;s   summary'>\
            <meta property=\"og:image\" content=\"/img/cover.png\">\
            </head></html>";
        let base = Url::parse("https://example.com/docs/page").unwrap();
        let info = parse_page(html, &base);
        assert_eq!(info.title, "The \"real\" title");
        assert_eq!(info.description, "A page’s summary");
        assert_eq!(
            info.image.as_deref(),
            Some("https://example.com/img/cover.png")
        );
        assert_eq!(info.site, "example.com");
    }

    #[test]
    fn a_title_tag_is_the_fallback() {
        let base = Url::parse("https://example.com/").unwrap();
        let info = parse_page("<TITLE>  Plain\n title </TITLE>", &base);
        assert_eq!(info.title, "Plain title");
    }

    #[test]
    fn entities_decode() {
        assert_eq!(
            decode_entities("a &amp; b &#8212; c &#x41; &bogus; &nbsp;d"),
            "a & b — c A &bogus;  d"
        );
    }

    #[test]
    fn local_and_bad_addresses_never_fetch() {
        for bad in [
            "http://localhost/x",
            "http://127.0.0.1/x",
            "http://10.0.0.9/x",
            "http://[::1]/x",
            "file:///etc/passwd",
            "ftp://example.com/x",
            "not a url",
        ] {
            assert!(fetch_page(bad).is_err(), "should refuse {bad}");
        }
    }
}
