//! `import Logo from "./logo.svg?react"`: an SVG file as a component of React, as `svgr` makes it. The
//! same with `?component-solid` for Solid, which has the names of SVG.

use std::{fmt::Write, sync::LazyLock};

use anyhow::Result;
use regex::Regex;
use roxmltree::{Document, Node};
use serde_json::{Map, Value, json};

/// The names of React that are not those of SVG in camel case.
const NAMES: [(&str, &str); 3] =
    [("class", "className"), ("for", "htmlFor"), ("tabindex", "tabIndex")];

/// `stroke-width` and `xlink:href` in camel case.
fn camel_case(name: &str) -> String {
    let mut output = String::new();
    let mut is_start = false;
    for letter in name.chars() {
        match letter {
            '-' | ':' => is_start = true,
            letter if std::mem::take(&mut is_start) => output.extend(letter.to_uppercase()),
            letter => output.push(letter),
        }
    }
    output
}

fn attribute(name: &str) -> String {
    if name.starts_with("aria-") || name.starts_with("data-") {
        return name.into();
    }
    let known = NAMES.iter().find(|(own, _)| *own == name).map(|(_, react)| react.to_string());
    known.unwrap_or_else(|| camel_case(name))
}

/// `fill: red; --size: 1px` as the object that React takes.
fn style(css: &str) -> Value {
    let rules = css.split(';').filter_map(|rule| rule.split_once(':'));
    let rules = rules.map(|(name, value)| {
        let name = name.trim();
        let name = if name.starts_with("--") {
            name.to_string()
        } else {
            camel_case(name.strip_prefix("-ms-").map_or(name, |_| &name[1..]))
        };
        (name, json!(value.trim()))
    });
    Value::Object(rules.collect::<Map<_, _>>())
}

fn write(output: &mut String, node: Node<'_, '_>, is_root: bool, is_solid: bool) {
    if let Some(text) = node.text().filter(|_| node.is_text()) {
        if !text.trim().is_empty() {
            let _ = write!(output, "{{{}}}", json!(text));
        }
        return;
    }
    if !node.is_element() {
        return;
    }
    let source = node.document().input_text();
    let tag = node.tag_name().name();
    let _ = write!(output, "<{tag}");
    if is_root {
        for space in node.namespaces() {
            let name = space.name().map_or("xmlns".into(), |name| format!("xmlns:{name}"));
            let name = if is_solid { name } else { camel_case(&name) };
            if space.name() != Some("xml") {
                let _ = write!(output, " {name}={{{}}}", json!(space.uri()));
            }
        }
    }
    for own in node.attributes() {
        // The name as the file has it, with its prefix.
        let name = &source[own.range_qname()];
        let is_object = name == "style" && !is_solid;
        let value = if is_object { style(own.value()) } else { json!(own.value()) };
        let name = if is_solid { name.into() } else { attribute(name) };
        let _ = write!(output, " {name}={{{value}}}");
    }
    output.push_str(if is_root { " {...props}>" } else { ">" });
    for child in node.children() {
        write(output, child, false, is_solid);
    }
    let _ = write!(output, "</{tag}>");
}

/// The file as a data URL that a browser reads without base64, if nothing in it could break.
pub fn data_url(source: &str) -> Option<String> {
    static QUOTES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""[^"']*'[^"]*"|'[^'"]*"[^']*'"#).expect("a valid pattern"));
    static BETWEEN_TAGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r">\s+<").expect("a valid pattern"));
    if source.contains("<text") || source.contains("<foreignObject") || QUOTES.is_match(source) {
        return None;
    }
    let source = BETWEEN_TAGS.replace_all(source.trim(), "><").replace('"', "'");
    let source = source.replace('%', "%25").replace('#', "%23");
    let source = source.replace('<', "%3c").replace('>', "%3e");
    Some(format!(
        "data:image/svg+xml,{}",
        source.split_whitespace().collect::<Vec<_>>().join("%20")
    ))
}

/// The module of an SVG file.
pub fn component(source: &str, is_solid: bool) -> Result<String> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let document = Document::parse_with_options(source, options)?;
    let mut jsx = String::new();
    write(&mut jsx, document.root_element(), true, is_solid);
    Ok(format!("export default function Svg(props) {{\n  return {jsx};\n}}\n"))
}

#[cfg(test)]
mod tests {
    use super::{component, data_url};

    #[test]
    fn data_urls() {
        let url = data_url("<svg a=\"#b\">\n  <path  d=\"1%\"/>\n</svg>\n").unwrap();
        assert_eq!(url, "data:image/svg+xml,%3csvg%20a='%23b'%3e%3cpath%20d='1%25'/%3e%3c/svg%3e");
        assert!(data_url("<svg><text>a</text></svg>").is_none());
        assert!(data_url(r#"<svg a="it's"/>"#).is_none());
    }

    #[test]
    fn components() {
        let svg = r##"<?xml version="1.0"?>
<!-- A comment -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 8 8" class="icon">
  <path stroke-width="2" style="fill: red; -webkit-mask: none; --a: 1" aria-label="A &quot;b&quot;" d="M0 0"/>
  <use xlink:href="#a"/><text>1 &lt; 2 {x}</text>
</svg>"##;
        let code = component(svg, false).unwrap();
        for part in [
            r#"<svg xmlns={"http://www.w3.org/2000/svg"} xmlnsXlink={"http://www.w3.org/1999/xlink"} viewBox={"0 0 8 8"} className={"icon"} {...props}>"#,
            r#"strokeWidth={"2"} style={{"fill":"red","WebkitMask":"none","--a":"1"}} aria-label={"A \"b\""}"#,
            r##"<use xlinkHref={"#a"}></use><text>{"1 < 2 {x}"}</text></svg>"##,
        ] {
            assert!(code.contains(part), "{part}\n{code}");
        }
        let code = component(svg, true).unwrap();
        for part in [
            r#"xmlns:xlink={"http://www.w3.org/1999/xlink"} viewBox={"0 0 8 8"} class={"icon"} {...props}>"#,
            r#"stroke-width={"2"} style={"fill: red; -webkit-mask: none; --a: 1"}"#,
            r##"<use xlink:href={"#a"}>"##,
        ] {
            assert!(code.contains(part), "{part}\n{code}");
        }
        assert!(component("<svg>", false).is_err());
    }
}
