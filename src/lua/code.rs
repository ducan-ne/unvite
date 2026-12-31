//! `code`, the source of a file, and the patterns of `re`. A plugin edits parts of the source, so
//! the sourcemap stays right.

use mlua::{
    Error, FromLua, Function, IntoLua, Lua, Result, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use regex::{Captures, Regex};

/// What `re(…)` returns.
#[derive(Clone)]
pub struct Pattern(Regex);

impl Pattern {
    pub fn new(pattern: &str) -> Result<Self> {
        Regex::new(pattern).map(Self).map_err(Error::external)
    }
}

/// What to look for: a string, as it is, or a pattern.
enum Find {
    Text(String),
    Pattern(Pattern),
}

impl FromLua for Find {
    fn from_lua(value: Value, _: &Lua) -> Result<Self> {
        match value {
            Value::String(text) if !text.as_bytes().is_empty() => {
                Ok(Self::Text(text.to_str()?.to_string()))
            }
            Value::UserData(data) => Ok(Self::Pattern(data.borrow::<Pattern>()?.clone())),
            _ => Err(Error::runtime("expected a string that is not empty, or re(…)")),
        }
    }
}

impl Find {
    fn matches(&self, text: &str) -> Vec<Match> {
        match self {
            Self::Text(find) => text
                .match_indices(find)
                .map(|(start, found)| Match { start, end: start + found.len(), groups: vec![] })
                .collect(),
            Self::Pattern(pattern) => pattern.0.captures_iter(text).map(Match::new).collect(),
        }
    }
}

struct Match {
    start: usize,
    end: usize,
    groups: Vec<Option<String>>,
}

impl Match {
    fn new(captures: Captures<'_>) -> Self {
        let all = captures.get_match();
        let groups =
            captures.iter().skip(1).map(|group| group.map(|group| group.as_str().into())).collect();
        Self { start: all.start(), end: all.end(), groups }
    }

    /// `{ text = "…", "group 1", "group 2" }`. A group that is not in the match is `false`.
    fn to_table(&self, lua: &Lua, source: &str) -> Result<Table> {
        let table = lua.create_table()?;
        table.set("text", &source[self.start..self.end])?;
        for group in &self.groups {
            match group {
                Some(group) => table.push(group.as_str())?,
                None => table.push(false)?,
            }
        }
        Ok(table)
    }
}

/// What to put there: a string, or a function that gets the match. `nil` keeps the text.
enum With {
    Text(String),
    Function(Function),
}

impl FromLua for With {
    fn from_lua(value: Value, _: &Lua) -> Result<Self> {
        match value {
            Value::String(text) => Ok(Self::Text(text.to_str()?.to_string())),
            Value::Function(function) => Ok(Self::Function(function)),
            _ => Err(Error::runtime("expected a string or a function")),
        }
    }
}

pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

fn edits(lua: &Lua, source: &str, find: &Find, with: &With) -> Result<Vec<Edit>> {
    let mut edits = Vec::new();
    for found in find.matches(source) {
        let text = match with {
            With::Text(text) => Some(text.clone()),
            With::Function(function) => function.call(found.to_table(lua, source)?)?,
        };
        if let Some(text) = text {
            edits.push(Edit { start: found.start, end: found.end, text });
        }
    }
    Ok(edits)
}

fn find_in(lua: &Lua, source: &str, find: &Find) -> Result<Vec<Table>> {
    find.matches(source).iter().map(|found| found.to_table(lua, source)).collect()
}

impl UserData for Pattern {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("test", |_, this, text: String| Ok(this.0.is_match(&text)));
        methods.add_method("find", |lua, this, text: String| {
            find_in(lua, &text, &Find::Pattern(this.clone()))
        });
        methods.add_method("replace", |lua, this, (text, with): (String, With)| {
            let mut out = String::with_capacity(text.len());
            let mut last = 0;
            for edit in edits(lua, &text, &Find::Pattern(this.clone()), &with)? {
                out.push_str(&text[last..edit.start]);
                out.push_str(&edit.text);
                last = edit.end;
            }
            out.push_str(&text[last..]);
            Ok(out)
        });
    }
}

/// The source of a file, and the edits of a plugin. All of them are in terms of the source: an
/// edit does not see the ones before it.
pub struct Code {
    pub source: String,
    pub edits: Vec<Edit>,
    pub start: String,
    pub end: String,
}

impl Code {
    pub fn new(source: String) -> Self {
        Self { source, edits: Vec::new(), start: String::new(), end: String::new() }
    }

    /// The edits in the order of the source.
    pub fn sorted_edits(&mut self) -> Result<&[Edit]> {
        self.edits.sort_by_key(|edit| edit.start);
        for pair in self.edits.windows(2) {
            if pair[0].end > pair[1].start {
                let text = &self.source[pair[1].start..pair[1].end];
                return Err(Error::runtime(format!("two edits change the same text: {text}")));
            }
        }
        Ok(&self.edits)
    }
}

impl UserData for Code {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("text", |lua, this| this.source.as_str().into_lua(lua));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("find", |lua, this, find: Find| find_in(lua, &this.source, &find));
        methods.add_method_mut("replace", |lua, this, (find, with): (Find, With)| {
            let edits = edits(lua, &this.source, &find, &with)?;
            let count = edits.len();
            this.edits.extend(edits);
            Ok(count)
        });
        methods.add_method_mut("prepend", |_, this, text: String| {
            this.start.insert_str(0, &text);
            Ok(())
        });
        methods.add_method_mut("append", |_, this, text: String| {
            this.end.push_str(&text);
            Ok(())
        });
    }
}
