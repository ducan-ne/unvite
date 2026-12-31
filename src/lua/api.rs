//! What a plugin can call: `ctx`, `json`, `yaml`, `re` and `path`.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

use mlua::{
    Error, ExternalResult, Function, Lua, LuaSerdeExt, LuaString, Result, Table, Value,
    serde::DeserializeOptions,
};

use super::{Project, code::Pattern};

/// The JSON of a Lua value. Its keys are sorted: Lua has no order for them, and two builds of the
/// same app must be equal.
pub fn to_json(lua: &Lua, value: Value) -> Result<serde_json::Value> {
    lua.from_value_with(value, DeserializeOptions::new().sort_keys(true))
}

/// The Lua value of a JSON one. `Lua::to_value` makes a table of each number, because a crate of
/// Rolldown turns on `arbitrary_precision` of serde_json.
pub fn from_json(lua: &Lua, value: &serde_json::Value) -> Result<Value> {
    Ok(match value {
        serde_json::Value::Number(number) => match number.as_i64() {
            Some(integer) => Value::Integer(integer),
            None => Value::Number(number.as_f64().unwrap_or(f64::NAN)),
        },
        serde_json::Value::Array(list) => {
            let table = lua.create_table_with_capacity(list.len(), 0)?;
            // An empty one stays a list for `json.encode`.
            table.set_metatable(Some(lua.array_metatable()))?;
            for item in list {
                table.raw_push(from_json(lua, item)?)?;
            }
            Value::Table(table)
        }
        serde_json::Value::Object(object) => {
            let table = lua.create_table_with_capacity(0, object.len())?;
            for (key, item) in object {
                table.raw_set(key.as_str(), from_json(lua, item)?)?;
            }
            Value::Table(table)
        }
        simple => lua.to_value(simple)?,
    })
}

pub fn install(lua: &Lua) -> Result<()> {
    let json = lua.create_table()?;
    json.set(
        "decode",
        lua.create_function(|lua, text: String| {
            from_json(lua, &serde_json::from_str(&text).into_lua_err()?)
        })?,
    )?;
    json.set(
        "encode",
        lua.create_function(|lua, value: Value| Ok(to_json(lua, value)?.to_string()))?,
    )?;

    let yaml = lua.create_table()?;
    yaml.set(
        "decode",
        lua.create_function(|lua, text: String| {
            from_json(lua, &serde_yaml_ng::from_str(&text).into_lua_err()?)
        })?,
    )?;

    let path = lua.create_table()?;
    path.set(
        "join",
        lua.create_function(|_, parts: mlua::Variadic<String>| {
            Ok(parts.iter().collect::<PathBuf>().display().to_string())
        })?,
    )?;
    let part = |of: fn(&Path) -> Option<&std::ffi::OsStr>| {
        lua.create_function(move |_, path: String| {
            Ok(of(Path::new(&path)).map(|part| part.to_string_lossy().into_owned()))
        })
    };
    path.set("dirname", part(|path| path.parent().map(Path::as_os_str))?)?;
    path.set("basename", part(Path::file_name)?)?;
    path.set("extname", part(Path::extension)?)?;

    let globals = lua.globals();
    globals.set("json", json)?;
    globals.set("yaml", yaml)?;
    globals.set("path", path)?;
    globals.set("re", lua.create_function(|_, pattern: String| Pattern::new(&pattern))?)
}

/// A global that a hook sets would be in one Lua state only, so some files would not see it.
pub fn lock_globals(lua: &Lua) -> Result<()> {
    let metatable = lua.create_table()?;
    metatable.set(
        "__newindex",
        lua.create_function(|_, (_, name, _): (Table, Value, Value)| -> Result<()> {
            Err(Error::runtime(format!(
                "a hook cannot set the global {}: use `local`, or return data from setup",
                name.to_string()?
            )))
        })?,
    )?;
    lua.globals().set_metatable(Some(metatable))
}

/// A `ctx` for one call: what is in `base`, and what the hook adds to it.
pub fn context(lua: &Lua, base: &Table) -> Result<Table> {
    let metatable = lua.create_table()?;
    metatable.set("__index", base)?;
    let ctx = lua.create_table()?;
    ctx.set_metatable(Some(metatable))?;
    Ok(ctx)
}

/// What every hook finds in its `ctx`.
pub fn base(lua: &Lua, plugin: &str, project: &Project) -> Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("root", project.root.display().to_string())?;
    ctx.set("out_dir", project.out_dir.display().to_string())?;
    ctx.set("mode", project.mode.as_str())?;
    ctx.set("read", read(lua, project.root.clone(), |_| {})?)?;
    ctx.set("run", run(lua, project.root.clone())?)?;
    let plugin = plugin.to_string();
    ctx.set(
        "warn",
        lua.create_function(move |_, text: String| {
            eprintln!("warning: {plugin}: {text}");
            Ok(())
        })?,
    )?;
    Ok(ctx)
}

/// `ctx.read(path)`. `seen` gets each file.
pub fn read(
    lua: &Lua,
    root: PathBuf,
    seen: impl Fn(&Path) + Send + Sync + 'static,
) -> Result<Function> {
    lua.create_function(move |_, path: String| {
        let path = root.join(path);
        seen(&path);
        fs::read_to_string(&path)
            .map_err(|e| Error::runtime(format!("cannot read {}: {e}", path.display())))
    })
}

/// `ctx.run(command)`: what a command prints, without the line break at its end. A string goes to
/// the shell, a list is a program and its arguments.
fn run(lua: &Lua, root: PathBuf) -> Result<Function> {
    lua.create_function(move |lua, command: Value| {
        let words = match command {
            Value::String(line) => vec!["sh".into(), "-c".into(), line.to_string_lossy()],
            list => lua.from_value::<Vec<String>>(list)?,
        };
        let (program, args) =
            words.split_first().ok_or_else(|| Error::runtime("run: the command is empty"))?;
        let failed = |reason: String| Error::runtime(format!("{}: {reason}", words.join(" ")));
        let output = Command::new(program)
            .args(args)
            .current_dir(&root)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| failed(e.to_string()))?;
        if !output.status.success() {
            return Err(failed(output.status.to_string()));
        }
        let text = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
        lua.create_string(text)
    })
}

/// `ctx.define(name, value)`: a constant of the code.
pub fn define(lua: &Lua, defines: Arc<Mutex<BTreeMap<String, String>>>) -> Result<Function> {
    lua.create_function(move |lua, (name, value): (String, Value)| {
        let value = to_json(lua, value)?.to_string();
        defines.lock().map_err(|_| Error::runtime("poisoned"))?.insert(name, value);
        Ok(())
    })
}

/// `ctx.write(path, text)`.
pub fn write(lua: &Lua, root: PathBuf) -> Result<Function> {
    lua.create_function(move |_, (path, text): (String, LuaString)| {
        let path = root.join(path);
        let write = || {
            fs::create_dir_all(path.parent().unwrap_or(&root))?;
            fs::write(&path, text.as_bytes())
        };
        write().map_err(|e| Error::runtime(format!("cannot write {}: {e}", path.display())))
    })
}
