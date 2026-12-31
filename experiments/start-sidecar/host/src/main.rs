//! Compiles the modules of a folder for the client, the server and the provider of its server
//! functions, by the sidecar or by oj's port in this process, and prints what that costs.
//! host <root> <count> <out> native|<sidecar command…>

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use oj_compiler::{
    client_only_jsx::prune_client_only_jsx,
    env_fns::{Env, rewrite_env_fns},
    server_fns::{FsModules, Modules, rewrite_client, rewrite_server_provider, rewrite_ssr_caller},
};
use serde_json::{Value, json};

const SPLIT: &str = "?tss-serverfn-split";
const TARGETS: [(&str, &str, &str); 3] =
    [("client", "client", ""), ("ssr", "server", ""), ("provider", "server", SPLIT)];

fn resolve(root: &Path, importer: &str, source: &str) -> Option<String> {
    let base = match source.strip_prefix("@/") {
        Some(rest) => root.join("src").join(rest),
        None if source.starts_with('.') => Path::new(importer).parent()?.join(source),
        None => return None,
    };
    [".ts", ".tsx", "/index.ts", "/index.tsx"]
        .iter()
        .map(|end| PathBuf::from(format!("{}{end}", base.display())))
        .find(|path| path.is_file())?
        .canonicalize()
        .ok()
        .map(|path| path.display().to_string())
}

type Rewrite = fn(
    &str,
    &str,
    &dyn Modules,
) -> Result<Option<String>, oj_compiler::server_fns::ClientRewriteError>;

/// The order of oj's own Start build.
fn compile(
    source: &str,
    file: &str,
    rel: &str,
    target: usize,
    server_fns: Rewrite,
    modules: &FsModules,
) -> Result<Option<String>, String> {
    let env = if target == 0 { Env::Client } else { Env::Server };
    let mut code = None;
    if target != 0 {
        code = prune_client_only_jsx(source, file);
    }
    let input = code.as_deref().unwrap_or(source);
    code = rewrite_env_fns(input, file, env)?.or(code);
    let input = code.as_deref().unwrap_or(source);
    Ok(server_fns(input, rel, modules).map_err(|e| e.0)?.or(code))
}

fn save(out: &Path, target: &str, name: &str, code: &str) {
    let path = out.join(target).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, code).unwrap();
}

fn usage(who: i32) -> (f64, f64) {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(who, &mut usage) };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    (seconds(usage.ru_utime) + seconds(usage.ru_stime), usage.ru_maxrss as f64 / 1e6)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(&args[0]).canonicalize().unwrap();
    let count: usize = args[1].parse().unwrap();
    let out = PathBuf::from(&args[2]);
    let mut files: Vec<PathBuf> =
        fs::read_dir(root.join("src")).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    files.retain(|file| !file.ends_with("builder.ts"));
    files.truncate(count);
    let modules: Vec<(String, String)> = files
        .iter()
        .map(|file| (file.display().to_string(), fs::read_to_string(file).unwrap()))
        .collect();
    let name = |file: &str| file.rsplit('/').next().unwrap().to_string();

    let start = Instant::now();
    let mut results: Vec<(usize, usize, Result<Option<String>, String>)> = Vec::new();
    let (mut ready, mut calls) = (0.0, 0);
    let who = if args[3] == "native" {
        let threads: usize = args.get(4).map_or(1, |n| n.parse().unwrap());
        let (root, modules) = (&root, &modules);
        results = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|worker| {
                    scope.spawn(move || {
                        let fs_modules = FsModules::new(root);
                        let mut results = Vec::new();
                        for (at, (file, code)) in
                            modules.iter().enumerate().skip(worker).step_by(threads)
                        {
                            let rel = Path::new(file).strip_prefix(root).unwrap();
                            let rel = rel.to_str().unwrap();
                            for (target, run) in [
                                rewrite_client as Rewrite,
                                rewrite_ssr_caller,
                                rewrite_server_provider,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let code = compile(code, file, rel, target, run, &fs_modules);
                                results.push((at, target, code));
                            }
                        }
                        results
                    })
                })
                .collect();
            workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect()
        });
        libc::RUSAGE_SELF
    } else {
        let mut child = Command::new(&args[3])
            .args(&args[4..])
            .arg(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let stdout = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
        // A thread writes: with one thread, two full pipes would wait for each other.
        let (sender, messages) = std::sync::mpsc::channel::<String>();
        let writer = std::thread::spawn(move || {
            for message in messages {
                stdin.write_all(message.as_bytes()).unwrap();
            }
        });
        for (at, (file, code)) in modules.iter().enumerate() {
            for (target, (_, env, query)) in TARGETS.iter().enumerate() {
                let id = at * TARGETS.len() + target;
                let message =
                    json!({ "id": id, "env": env, "file": format!("{file}{query}"), "code": code });
                sender.send(format!("{message}\n")).unwrap();
            }
        }
        let mut lines = stdout.lines();
        while results.len() < modules.len() * TARGETS.len() {
            let message: HashMap<String, Value> =
                serde_json::from_str(&lines.next().expect("the sidecar ended").unwrap()).unwrap();
            if message.contains_key("ready") {
                ready = start.elapsed().as_secs_f64();
            } else if let Some(call) = message.get("call") {
                calls += 1;
                let value = match message.get("resolve") {
                    Some(source) => resolve(
                        &root,
                        message.get("importer").and_then(Value::as_str).unwrap_or_default(),
                        source.as_str().unwrap(),
                    ),
                    None => fs::read_to_string(message["load"].as_str().unwrap()).ok(),
                };
                sender.send(format!("{}\n", json!({ "reply": call, "value": value }))).unwrap();
            } else {
                let id = message["id"].as_u64().unwrap() as usize;
                let result = match message.get("error") {
                    Some(error) => Err(error.to_string()),
                    None => Ok(message["code"].as_str().map(String::from)),
                };
                results.push((id / TARGETS.len(), id % TARGETS.len(), result));
            }
        }
        drop(sender);
        writer.join().unwrap();
        child.wait().unwrap();
        libc::RUSAGE_CHILDREN
    };
    let total = start.elapsed().as_secs_f64();
    let (cpu, memory) = usage(who);
    let errors = results.iter().filter(|(.., result)| result.is_err()).count();
    println!("{:.0} {:.0} {:.0} {memory:.0} {calls} {errors}", ready * 1e3, total * 1e3, cpu * 1e3);
    if out.as_os_str() != "-" {
        for (at, target, result) in results {
            let code = match result {
                Ok(code) => code.unwrap_or_else(|| "// not changed".into()),
                Err(error) => format!("// error: {error}"),
            };
            save(&out, TARGETS[target].0, &name(&modules[at].0), &code);
        }
    }
}
