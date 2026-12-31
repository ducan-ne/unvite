//! What the terminal shows, and the keys that it takes.

use std::{
    io::{IsTerminal, stdin},
    time::Instant,
};

use anstream::{eprintln, print, println};
use jiff::Zoned;
use owo_colors::OwoColorize;
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};
use url::Url;

use super::Listening;
use crate::config::{Open, Server};

fn line(text: &str) -> String {
    let time = Zoned::now().strftime("%-I:%M:%S %p").to_string();
    format!("{} {} {text}", time.dimmed(), "[unvite]".cyan().bold())
}

pub fn info(text: &str) {
    println!("{}", line(text));
}

pub fn warn(text: &str) {
    eprintln!("{}", line(&text.yellow().to_string()));
}

pub fn error(text: &str) {
    eprintln!("{}", line(text));
}

pub fn clear() {
    if std::io::stdout().is_terminal() {
        print!("\x1b[2J\x1b[3J\x1b[H");
    }
}

pub fn ready(start: Instant) {
    let name = format!("UNVITE v{}", env!("CARGO_PKG_VERSION"));
    let time = format!("{} ms", start.elapsed().as_millis());
    let time = format!("{} {}", "ready in".dimmed(), time.bold());
    println!("\n  {}  {time}\n", name.green().bold());
}

pub fn urls(listening: &Listening, server: &Server) {
    let port = format!(":{}{}", listening.port, listening.base);
    let paint = |url: &str| {
        let start = format!("{}:", url.strip_suffix(&port).unwrap_or(url));
        let port = listening.port.cyan().bold().to_string();
        format!("{}{port}{}", start.cyan(), listening.base.cyan())
    };
    let network = listening.network();
    let arrow = "➜".green().to_string();
    for url in &listening.local() {
        println!("  {arrow}  {}:   {}", "Local".bold(), paint(url));
    }
    let longest = network.iter().map(|(url, _)| url.len()).max().unwrap_or(0);
    for (url, interface) in &network {
        let space = " ".repeat(longest - url.len() + 2);
        println!("  {arrow}  {}: {}{space}{}", "Network".bold(), paint(url), interface.dimmed());
    }
    if network.is_empty() && server.host.is_none() {
        println!(
            "  {arrow}  {}{}{}{}",
            "Network".bold().dimmed(),
            ": use ".dimmed(),
            "--host".bold(),
            " to expose".dimmed()
        );
    }
}

/// Opens the page that `open` names.
pub fn open(listening: &Listening, server: &Server) {
    let url = listening.url();
    let page = match &server.open {
        Some(Open::Path(path)) => Url::parse(&url).and_then(|url| url.join(path)),
        _ => Url::parse(&url),
    };
    if let Err(e) = open::that_detached(page.map_or(url, String::from)) {
        warn(&format!("cannot open the browser: {e}"));
    }
}

/// The keys of a server, and what each does.
pub struct Keys {
    known: &'static [(&'static str, &'static str)],
    lines: Option<Lines<BufReader<Stdin>>>,
}

impl Keys {
    /// Reads them if a person is at the terminal.
    pub fn new(known: &'static [(&'static str, &'static str)]) -> Self {
        let lines = stdin().is_terminal().then(|| BufReader::new(tokio::io::stdin()).lines());
        if lines.is_some() {
            println!(
                "{}{}{}{}",
                "  ➜".green().dimmed(),
                "  press ".dimmed(),
                "h + enter".bold(),
                " to show help".dimmed()
            );
        }
        Self { known, lines }
    }

    /// The next one. It never comes without a terminal.
    pub async fn next(&mut self) -> String {
        while let Some(lines) = &mut self.lines {
            let Ok(Some(line)) = lines.next_line().await else {
                self.lines = None;
                break;
            };
            let key = line.trim().to_lowercase();
            if key == "h" {
                println!("\n  Shortcuts");
                for (key, action) in self.known {
                    let key = format!("{key} + enter");
                    let action = format!(" to {action}");
                    println!("{}{}{}", "  press ".dimmed(), key.bold(), action.dimmed());
                }
            } else if self.known.iter().any(|(known, _)| *known == key) {
                return key;
            }
        }
        std::future::pending().await
    }
}
