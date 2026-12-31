//! The tree of a page, from its source to a module.

use std::{collections::HashSet, sync::LazyLock};

use anyhow::{Context, Result, anyhow};
use regex::Regex;
use satteri_arena::{Arena, Hast, StringRef, codec::decode_string_ref_data};
use satteri_ast::{
    hast::{
        HastNodeType,
        codec::{
            decode_element_prop, decode_element_prop_count, decode_element_tag, encode_element_data,
        },
        mdast_arena_to_hast_arena_with_options, text_content,
    },
    mdast::{MdastNodeType, encode_mdx_jsx_element_data},
    shared::{MDX_ATTR_EXPRESSION_PROP, PROP_STRING},
};
use satteri_parser::{MDX_OPTIONS, Options, Positions, parse_document};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::highlight::Highlighter;

/// After these, the text of a page has a space.
const BLOCKS: [&str; 9] = ["p", "li", "pre", "td", "th", "br", "dt", "dd", "blockquote"];

/// Curly quotes, and no math: `$` is a price in most pages, and math needs a renderer.
const SYNTAX: Options =
    MDX_OPTIONS.difference(Options::ENABLE_MATH).union(Options::ENABLE_SMART_PUNCTUATION);

/// What GitHub leaves out of the id of a heading.
static NOT_IN_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}\p{Pc} -]").expect("a valid pattern"));

pub struct Page {
    tree: Arena<Hast>,
    frontmatter: Value,
    /// The headings, with the node of each.
    headings: Vec<(u32, Heading)>,
}

#[derive(Clone, Serialize)]
struct Heading {
    depth: u8,
    id: String,
    title: String,
}

/// The text from a heading to the next one, for a search.
#[derive(Default, Serialize)]
struct Section {
    /// Empty before the first heading.
    id: String,
    title: String,
    text: String,
}

/// What follows ``` in the source.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Fence {
    lang: String,
    meta: String,
}

type Prop = (StringRef, u8, StringRef);

impl Page {
    pub fn parse(source: &str) -> Result<Self> {
        let (document, errors) = parse_document(source, SYNTAX, Positions::Track, None);
        if let Some(error) = errors.first() {
            return Err(anyhow!(
                "{}",
                satteri_mdxjs::parse_error_to_message(source, error.offset, &error.message)
            ));
        }
        let yaml = document
            .get_children(0)
            .iter()
            .find(|node| document.get_node(**node).node_type == MdastNodeType::Yaml as u8)
            .map(|node| document.get_str(decode_string_ref_data(document.get_type_data(*node))));
        let frontmatter = match yaml.filter(|yaml| !yaml.trim().is_empty()) {
            Some(yaml) => serde_yaml_ng::from_str(yaml).context("the frontmatter")?,
            None => json!({}),
        };
        let mut tree = mdast_arena_to_hast_arena_with_options(&document, &Default::default());
        tree.mdx = true;
        let mut page = Self { tree, frontmatter, headings: Vec::new() };
        page.find_headings();
        Ok(page)
    }

    /// The nodes of the page, in the order of the source.
    fn nodes(&self) -> Vec<u32> {
        let mut nodes = Vec::with_capacity(self.tree.len());
        let mut next = vec![0];
        while let Some(node) = next.pop() {
            nodes.push(node);
            next.extend(self.tree.get_children(node).iter().rev());
        }
        nodes
    }

    fn tag(&self, node: u32) -> Option<&str> {
        let is_element = self.tree.get_node(node).node_type == HastNodeType::Element as u8;
        is_element.then(|| self.tree.get_str(decode_element_tag(self.tree.get_type_data(node))))
    }

    fn find_headings(&mut self) {
        let mut ids = HashSet::new();
        for node in self.nodes() {
            let depth = self
                .tag(node)
                .and_then(|tag| tag.strip_prefix('h'))
                .and_then(|depth| depth.parse().ok())
                .filter(|depth| (1..=6).contains(depth));
            let Some(depth) = depth else { continue };
            let title = text_content(&self.tree, node).trim().to_string();
            let id = NOT_IN_ID.replace_all(&title.to_lowercase(), "").replace(' ', "-");
            let id = (0..)
                .map(|n| if n == 0 { id.clone() } else { format!("{id}-{n}") })
                .find(|id| !ids.contains(id))
                .unwrap_or_default();
            ids.insert(id.clone());
            self.headings.push((node, Heading { depth, id, title }));
        }
    }

    fn sections(&self) -> Vec<Section> {
        let mut sections = vec![Section::default()];
        let mut headings = self.headings.iter().peekable();
        let mut next = vec![(0, false)];
        while let Some((node, is_done)) = next.pop() {
            if let Some((_, heading)) = headings.next_if(|(heading, _)| *heading == node) {
                sections.push(Section {
                    id: heading.id.clone(),
                    title: heading.title.clone(),
                    text: String::new(),
                });
                continue;
            }
            let text = &mut sections.last_mut().expect("the first section").text;
            if is_done {
                text.push(' ');
            } else if self.tree.get_node(node).node_type == HastNodeType::Text as u8 {
                let data = self.tree.get_type_data(node);
                text.push_str(self.tree.get_str(decode_string_ref_data(data)));
            } else {
                if self.tag(node).is_some_and(|tag| BLOCKS.contains(&tag)) {
                    next.push((node, true));
                }
                next.extend(self.tree.get_children(node).iter().rev().map(|node| (*node, false)));
            }
        }
        for section in &mut sections {
            section.text = section.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        sections.retain(|section| !section.id.is_empty() || !section.text.is_empty());
        sections
    }

    /// The module of `?meta`, and what a page exports next to its component.
    pub fn meta(&self) -> String {
        let toc: Vec<_> = self.headings.iter().map(|(_, heading)| heading).collect();
        format!(
            "export const frontmatter = {};\nexport const toc = {};\n",
            self.frontmatter,
            json!(toc)
        )
    }

    /// The module of `?sections`.
    pub fn search(&self) -> String {
        format!("export default {};\n", json!(self.sections()))
    }

    pub fn component(mut self, highlighter: &Highlighter) -> Result<String> {
        let exports = self.meta();
        for (node, heading) in std::mem::take(&mut self.headings) {
            self.add_props(node, &[("id", &heading.id)]);
        }
        for node in self.nodes() {
            if self.tag(node) == Some("pre")
                && let &[code] = self.tree.get_children(node)
                && self.tag(code) == Some("code")
            {
                self.highlight(node, code, highlighter)?;
            }
        }
        let code = satteri_mdxjs::compile_hast_arena(&self.tree, &Default::default())
            .map_err(|e| anyhow!("{e}"))?;
        Ok(format!("{code}\n{exports}"))
    }

    /// Adds strings to the props of an element.
    fn add_props(&mut self, node: u32, added: &[(&str, &str)]) {
        let data = self.tree.get_type_data(node);
        let tag = decode_element_tag(data);
        let mut props: Vec<Prop> =
            (0..decode_element_prop_count(data)).map(|n| decode_element_prop(data, n)).collect();
        for (name, value) in added {
            let name = self.tree.alloc_string(name);
            props.push((name, PROP_STRING, self.tree.alloc_string(value)));
        }
        self.tree.set_type_data(node, &encode_element_data(tag, &props));
    }

    /// `<pre>` gets the language and the rest of the fence, and `<code>` its colors as HTML: React
    /// has no element for each token then.
    fn highlight(&mut self, pre: u32, code: u32, highlighter: &Highlighter) -> Result<()> {
        let Some(fence) = self.tree.get_node_data(code) else { return Ok(()) };
        let fence: Fence = serde_json::from_slice(fence)?;
        self.add_props(pre, &[("data-language", &fence.lang), ("data-meta", &fence.meta)]);
        let text = text_content(&self.tree, code);
        let Some(html) = highlighter.html(text.trim_end_matches('\n'), &fence.lang)? else {
            return Ok(());
        };
        let name = self.tree.alloc_string("code");
        let prop = self.tree.alloc_string("dangerouslySetInnerHTML");
        let value = self.tree.alloc_string(&format!("{{ __html: {} }}", json!(&*html)));
        let is_not_replaced = true;
        self.tree.set_children(code, &[]);
        self.tree.set_node_type(code, HastNodeType::MdxJsxElement as u8);
        self.tree.set_type_data(
            code,
            &encode_mdx_jsx_element_data(
                name,
                &[(MDX_ATTR_EXPRESSION_PROP, prop, value)],
                is_not_replaced,
            ),
        );
        Ok(())
    }
}
