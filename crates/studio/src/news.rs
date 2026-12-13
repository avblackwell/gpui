//! What Welcome shows besides projects: tutorials from the Qt Design Studio manual, and
//! news from the Qt blog's feed. The feed is fetched in the background at most once a
//! day and kept beside the settings, so the last news still shows offline.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

/// The Qt blog's RSS feed.
pub const FEED_URL: &str = "https://www.qt.io/blog/rss.xml";

/// How long fetched news stays fresh.
const FRESH: Duration = Duration::from_secs(24 * 60 * 60);

/// A tutorial: its title, a line about it, and the manual page it is on.
pub struct Tutorial {
    pub title: &'static str,
    pub detail: &'static str,
    pub url: &'static str,
}

/// The manual's tutorials that use what this editor has; 3D and effect tutorials are
/// left out.
pub const TUTORIALS: [Tutorial; 9] = [
    Tutorial {
        title: "Login UI: Components",
        detail: "Build a login screen from components.",
        url: "https://doc.qt.io/qtdesignstudio/qtdesignstudio-loginui1-example.html",
    },
    Tutorial {
        title: "Login UI: Positioning",
        detail: "Lay it out with anchors and layouts.",
        url: "https://doc.qt.io/qtdesignstudio/qtdesignstudio-loginui2-example.html",
    },
    Tutorial {
        title: "Login UI: States",
        detail: "Switch between login and account creation.",
        url: "https://doc.qt.io/qtdesignstudio/qtdesignstudio-loginui3-example.html",
    },
    Tutorial {
        title: "Login UI: Timeline",
        detail: "Animate the switch with the timeline.",
        url: "https://doc.qt.io/qtdesignstudio/qtdesignstudio-loginui4-example.html",
    },
    Tutorial {
        title: "Timeline animation",
        detail: "Keyframe a progress bar and its indicator.",
        url: "https://doc.qt.io/qtdesignstudio/animation-tutorial.html",
    },
    Tutorial {
        title: "Animated state transitions",
        detail: "Animate the changes between states.",
        url: "https://doc.qt.io/qtdesignstudio/state-transition-animations.html",
    },
    Tutorial {
        title: "Adding multi-language support",
        detail: "Translate a project and switch languages.",
        url: "https://doc.qt.io/qtdesignstudio/multilanguage-tutorial.html",
    },
    Tutorial {
        title: "Single-page navigation web app",
        detail: "Navigate between pages of a web application.",
        url: "https://doc.qt.io/qtdesignstudio/design-viewer-single-page-navigation.html",
    },
    Tutorial {
        title: "A C++ backend for your UI",
        detail: "Connect a design to logic written in C++.",
        url: "https://doc.qt.io/qtdesignstudio/robotarm-example.html",
    },
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewsItem {
    pub title: String,
    pub link: String,
    /// The date as the feed writes it, such as `Thu, 10 Dec 2026 14:23:36 GMT`.
    pub date: String,
}

impl NewsItem {
    /// The date without the weekday and time: `10 Dec 2026`.
    pub fn short_date(&self) -> String {
        let date = self
            .date
            .split_once(", ")
            .map_or(self.date.as_str(), |(_, d)| d);
        date.split_whitespace()
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Text with the five XML entities and numeric character references decoded.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text inside the first `<tag>...</tag>` in `xml`.
fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let mut from = 0;
    loop {
        let start = from + xml[from..].find(&open)?;
        let after = &xml[start + open.len()..];
        // `<title>` but not `<titleImage>`.
        if after.starts_with('>') || after.starts_with(char::is_whitespace) {
            let body_start = start + open.len() + after.find('>')? + 1;
            let close = format!("</{tag}>");
            let end = body_start + xml[body_start..].find(&close)?;
            return Some(&xml[body_start..end]);
        }
        from = start + open.len();
    }
}

/// The items of an RSS 2.0 feed, in feed order.
pub fn parse_feed(xml: &str) -> Vec<NewsItem> {
    let mut items = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<item") {
        let Some(end) = rest[start..].find("</item>") else {
            break;
        };
        let item = &rest[start..start + end];
        rest = &rest[start + end + 7..];
        let field = |tag| element(item, tag).map(decode_cdata_or_entities);
        let (Some(title), Some(link)) = (field("title"), field("link")) else {
            continue;
        };
        if title.is_empty() || !link.starts_with("http") {
            continue;
        }
        items.push(NewsItem {
            title,
            link,
            date: field("pubDate").unwrap_or_default(),
        });
    }
    items
}

fn decode_cdata_or_entities(text: &str) -> String {
    let text = text.trim();
    match text
        .strip_prefix("<![CDATA[")
        .and_then(|t| t.strip_suffix("]]>"))
    {
        Some(inner) => inner.trim().to_string(),
        None => decode_entities(text),
    }
}

/// Where the last news is kept.
pub fn cache_path() -> Option<PathBuf> {
    crate::dock::workspaces::default_path().map(|p| p.with_file_name("news.json"))
}

/// The news kept at `path`, and whether it is still fresh.
pub fn load_cache(path: &Path) -> (Vec<NewsItem>, bool) {
    let items = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let fresh = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < FRESH);
    (items, fresh)
}

pub fn save_cache(path: &Path, items: &[NewsItem]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(items) {
        let _ = std::fs::write(path, text);
    }
}

/// Fetches the feed. Blocking: run it off the main thread.
#[cfg(target_family = "wasm")]
pub fn fetch() -> Result<Vec<NewsItem>, String> {
    Err("news is not fetched in the browser".into())
}

/// Fetches the feed. Blocking: run it off the main thread.
#[cfg(not(target_family = "wasm"))]
pub fn fetch() -> Result<Vec<NewsItem>, String> {
    let agent = crate::assistant::http_agent(Duration::from_secs(15));
    let mut response = agent.get(FEED_URL).call().map_err(|e| e.to_string())?;
    if response.status().as_u16() >= 400 {
        return Err(format!("the feed answered {}", response.status()));
    }
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let items = parse_feed(&text);
    if items.is_empty() {
        return Err("the feed has no items".into());
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeds_give_titles_links_and_dates() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
<channel>
  <title>Qt Blog</title>
  <link>https://www.qt.io/blog</link>
  <item>
    <title>Qt Design Studio 4.8 &amp; more &#8211; released</title>
    <link>https://www.qt.io/blog/qt-design-studio-4.8-released</link>
    <description>&lt;p&gt;Hello&lt;/p&gt;</description>
    <pubDate>Thu, 10 Dec 2026 14:23:36 GMT</pubDate>
  </item>
  <item>
    <title><![CDATA[Commercial LTS <Qt> 6.8.10]]></title>
    <link>https://www.qt.io/blog/lts</link>
    <pubDate>Wed, 09 Dec 2026 07:48:27 GMT</pubDate>
  </item>
  <item><title>No link</title></item>
</channel>
</rss>"#;
        let items = parse_feed(xml);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Qt Design Studio 4.8 & more – released");
        assert_eq!(
            items[0].link,
            "https://www.qt.io/blog/qt-design-studio-4.8-released"
        );
        assert_eq!(items[0].short_date(), "10 Dec 2026");
        assert_eq!(items[1].title, "Commercial LTS <Qt> 6.8.10");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("news.json");
        assert_eq!(load_cache(&path), (Vec::new(), false));
        save_cache(&path, &items);
        assert_eq!(load_cache(&path), (items, true));
    }
}
