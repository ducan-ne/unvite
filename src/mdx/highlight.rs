//! The colors of code blocks, by TextMate grammars and themes of VS Code.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use anyhow::{Result, anyhow};
use giallo::{FontStyle, HighlightOptions, HighlightedText, Registry, Style, ThemeVariant};
use xxhash_rust::xxh3::xxh3_128;

const DIAGRAM: &str = "mermaid";

#[derive(Debug)]
pub struct Highlighter {
    themes: ThemeVariant<String>,
    /// The grammars and the themes, from the first code block of a build to `release`.
    registry: Mutex<Option<Arc<Registry>>>,
    /// The HTML of each code block, by the hash of its language and its code. The client and the
    /// server have the same pages.
    done: Mutex<HashMap<u128, Option<Arc<str>>>>,
}

impl Highlighter {
    /// `themes` has one theme, or a light and a dark one.
    pub fn new(themes: &[String]) -> Self {
        let themes = match themes {
            [light, dark] => ThemeVariant::Dual { light: light.clone(), dark: dark.clone() },
            _ => ThemeVariant::Single(themes.first().cloned().unwrap_or_default()),
        };
        Self { themes, registry: Mutex::default(), done: Mutex::default() }
    }

    fn registry(&self) -> Result<Arc<Registry>> {
        let mut registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(registry) = &*registry {
            return Ok(Arc::clone(registry));
        }
        let mut new = Registry::builtin().map_err(|e| anyhow!("{e}"))?;
        new.link_grammars();
        Ok(Arc::clone(registry.insert(Arc::new(new))))
    }

    /// Frees the grammars. The patterns that they compile to need more than 100 MB.
    pub fn release(&self) {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    /// The HTML in `<code>`: a `<span class="line">` for each line. None for a language that is
    /// not known, and for a diagram, which the app draws from its source.
    pub fn html(&self, code: &str, language: &str) -> Result<Option<Arc<str>>> {
        if language == DIAGRAM {
            return Ok(None);
        }
        let key = xxh3_128(format!("{language}\n{code}").as_bytes());
        let done = || self.done.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(html) = done().get(&key) {
            return Ok(html.clone());
        }
        let html = self.highlight(code, language)?.map(Arc::from);
        done().insert(key, html.clone());
        Ok(html)
    }

    fn highlight(&self, code: &str, language: &str) -> Result<Option<String>> {
        let registry = self.registry()?;
        if !registry.contains_grammar(language) {
            return Ok(None);
        }
        let themes = match &self.themes {
            ThemeVariant::Single(theme) => ThemeVariant::Single(theme.as_str()),
            ThemeVariant::Dual { light, dark } => {
                ThemeVariant::Dual { light: light.as_str(), dark: dark.as_str() }
            }
        };
        let code = registry
            .highlight(code, &HighlightOptions::new(language, themes))
            .map_err(|e| anyhow!("{e}"))?;
        let default = match &code.theme {
            ThemeVariant::Single(theme) => ThemeVariant::Single(theme.default_style),
            ThemeVariant::Dual { light, dark } => {
                ThemeVariant::Dual { light: light.default_style, dark: dark.default_style }
            }
        };
        let lines: Vec<_> = code.tokens.iter().map(|tokens| line(tokens, &default)).collect();
        Ok(Some(lines.join("\n")))
    }
}

/// A line has one element for all the tokens in a row with the same style.
fn line(tokens: &[HighlightedText], default: &ThemeVariant<Style>) -> String {
    let mut html = String::from("<span class=\"line\">");
    for run in tokens.chunk_by(|one, next| one.style == next.style) {
        let text: String = run.iter().map(|token| token.text.as_str()).collect();
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        match run.first().map(|token| css(&token.style, default)).filter(|css| !css.is_empty()) {
            Some(css) => html.push_str(&format!("<span style=\"{css}\">{text}</span>")),
            None => html.push_str(&text),
        }
    }
    html + "</span>"
}

/// What differs from the text of the theme.
fn css(style: &ThemeVariant<Style>, default: &ThemeVariant<Style>) -> String {
    let color = match style {
        _ if style == default => return String::new(),
        ThemeVariant::Single(style) => style.foreground.as_hex(),
        ThemeVariant::Dual { light, dark } => {
            format!("light-dark({},{})", light.foreground.as_hex(), dark.foreground.as_hex())
        }
    };
    let (ThemeVariant::Single(Style { font_style, .. })
    | ThemeVariant::Dual { light: Style { font_style, .. }, .. }) = style;
    let mut css = format!("color:{color}");
    for (flag, rule) in [
        (FontStyle::ITALIC, ";font-style:italic"),
        (FontStyle::BOLD, ";font-weight:bold"),
        (FontStyle::UNDERLINE, ";text-decoration:underline"),
        (FontStyle::STRIKETHROUGH, ";text-decoration:line-through"),
    ] {
        if font_style.contains(flag) {
            css.push_str(rule);
        }
    }
    css
}
