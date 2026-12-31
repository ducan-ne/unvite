//! `${NAME}` in the strings of unvite.toml: the variables of the environment.

use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use regex::{Captures, Regex};
use toml::{Table, Value};

/// `$${`, which stands for `${`, then `${NAME}` and `${NAME:-default}`, then what is neither.
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\$\{|\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}|\$\{")
        .expect("a valid pattern")
});

type Variable<'a> = &'a dyn Fn(&str) -> Option<String>;

fn expand_text(text: &str, variable: Variable) -> Result<String> {
    let value_of = |found: &Captures<'_>| {
        if &found[0] == "$${" {
            return Ok("${".to_string());
        }
        let Some(name) = found.get(1).map(|name| name.as_str()) else {
            bail!("\"{text}\": a variable is ${{NAME}} or ${{NAME:-default}}. $${{ stands for ${{");
        };
        let value = variable(name);
        match found.get(2) {
            Some(default) => {
                Ok(value.filter(|value| !value.is_empty()).unwrap_or(default.as_str().into()))
            }
            None => value.with_context(|| format!("the variable {name} is not set")),
        }
    };
    let mut output = String::with_capacity(text.len());
    let mut end = 0;
    for found in VARIABLE.captures_iter(text) {
        let range = found.get_match().range();
        output.push_str(&text[end..range.start]);
        output.push_str(&value_of(&found)?);
        end = range.end;
    }
    output.push_str(&text[end..]);
    Ok(output)
}

fn expand_value(value: &mut Value, variable: Variable) -> Result<()> {
    match value {
        Value::String(text) => *text = expand_text(text, variable)?,
        Value::Array(items) => {
            for item in items {
                expand_value(item, variable)?;
            }
        }
        Value::Table(table) => expand(table, variable)?,
        _ => {}
    }
    Ok(())
}

pub fn expand(table: &mut Table, variable: Variable) -> Result<()> {
    for (key, value) in table.iter_mut() {
        expand_value(value, variable).with_context(|| format!("`{key}`"))?;
    }
    Ok(())
}
