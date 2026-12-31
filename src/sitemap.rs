//! sitemap.xml, with the prerendered pages and what the plugins of the app change in it.

use std::{collections::BTreeMap, sync::LazyLock};

use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

static META: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<meta\b[^>]*>").expect("a valid pattern"));

/// A date, or a date with a time and its zone.
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d{4}-\d\d-\d\d(T\d\d:\d\d(:\d\d(\.\d+)?)?(Z|[+-]\d\d:\d\d))?$")
        .expect("a valid pattern")
});

/// A page in the sitemap, as the Lua hook `sitemap` sees it.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    /// The page itself, for a hook that reads it.
    pub html: Option<String>,
    lastmod: Option<String>,
    changefreq: Option<String>,
    priority: Option<f64>,
    /// The page in other languages: a path or a URL for each language.
    #[serde(default)]
    alternates: BTreeMap<String, String>,
}

impl Entry {
    /// None for a page that search engines must not show.
    pub fn new(path: &str, html: String) -> Option<Self> {
        let is_hidden = META
            .find_iter(&html)
            .any(|tag| tag.as_str().contains("\"robots\"") && tag.as_str().contains("noindex"));
        (!is_hidden).then(|| Self { path: path.into(), html: Some(html), ..Self::default() })
    }

    fn xml(&self, origin: &Url) -> Result<String> {
        let url = origin.join(&self.path)?;
        ensure!(url.origin() == origin.origin(), "the page is not on {origin}");
        let mut xml = format!("  <url><loc>{}</loc>", escape(url.as_str()));
        if let Some(date) = &self.lastmod {
            ensure!(DATE.is_match(date), "lastmod is not a date such as 2026-12-31: {date}");
        }
        for (tag, value) in [
            ("lastmod", self.lastmod.clone()),
            ("changefreq", self.changefreq.clone()),
            ("priority", self.priority.map(|value| value.to_string())),
        ] {
            if let Some(value) = value {
                xml.push_str(&format!("<{tag}>{}</{tag}>", escape(&value)));
            }
        }
        for (language, page) in &self.alternates {
            xml.push_str(&format!(
                "<xhtml:link rel=\"alternate\" hreflang=\"{}\" href=\"{}\"/>",
                escape(language),
                escape(origin.join(page)?.as_str())
            ));
        }
        Ok(xml + "</url>\n")
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

pub fn render(origin: &Url, entries: &[Entry]) -> Result<String> {
    let urls = entries
        .iter()
        .map(|entry| entry.xml(origin).with_context(|| format!("the sitemap: {}", entry.path)))
        .collect::<Result<String>>()?;
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" \
         xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n{urls}</urlset>\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(entry: serde_json::Value) -> Result<String, String> {
        let origin = Url::parse("https://a.example").unwrap();
        render(&origin, &[serde_json::from_value(entry).unwrap()]).map_err(|e| format!("{e:#}"))
    }

    #[test]
    fn writes_an_entry() {
        let xml = xml(serde_json::json!({
            "path": "/q&a",
            "lastmod": "2026-12-31T10:00:00+07:00",
            "priority": 0.8,
            "alternates": { "vi": "/vi/q&a", "ja": "https://ja.example/" },
        }));
        assert!(
            xml.as_ref().unwrap().contains(
                "<url><loc>https://a.example/q&amp;a</loc>\
                 <lastmod>2026-12-31T10:00:00+07:00</lastmod><priority>0.8</priority>\
                 <xhtml:link rel=\"alternate\" hreflang=\"ja\" href=\"https://ja.example/\"/>\
                 <xhtml:link rel=\"alternate\" hreflang=\"vi\" href=\"https://a.example/vi/q&amp;a\"/>\
                 </url>"
            ),
            "{xml:?}"
        );
    }

    #[test]
    fn mistakes() {
        let other = xml(serde_json::json!({ "path": "https://b.example/" })).unwrap_err();
        assert!(other.contains("the page is not on https://a.example/"), "{other}");
        let date = xml(serde_json::json!({ "path": "/", "lastmod": "31/12/2026" })).unwrap_err();
        assert!(date.contains("the sitemap: /: lastmod is not a date"), "{date}");
    }

    #[test]
    fn leaves_out_hidden_pages() {
        let is_shown = |html: &str| Entry::new("/", html.into()).is_some();
        assert!(is_shown(r#"<meta name="description" content="noindex">"#));
        assert!(!is_shown(r#"<meta content="noindex, follow" name="robots"/>"#));
    }
}
