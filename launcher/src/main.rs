use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::PathBuf,
    process::Command,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECKSUMS: &str = include_str!("../checksums.txt");

fn fetch(dir: &std::path::Path, asset: &str, expected: &str) -> io::Result<()> {
    let url = format!("https://github.com/ducan-ne/unvite/releases/download/v{VERSION}/{asset}");
    eprintln!("Downloading {url}");
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let status = Command::new("curl")
        .args(["-qfsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "3"])
        .arg(url)
        .stdout(tmp.reopen()?)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("curl failed with {status}")));
    }
    let mut hash = Sha256::new();
    io::copy(&mut tmp, &mut hash)?;
    if format!("{:x}", hash.finalize()) != expected {
        return Err(io::Error::other("unvite release checksum mismatch"));
    }
    tmp.as_file().set_permissions(fs::Permissions::from_mode(0o755))?;
    tmp.persist(dir.join("unvite"))?;
    Ok(())
}

fn main() -> io::Result<()> {
    let asset = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "unvite-aarch64-apple-darwin.bin"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")) {
        "unvite-x86_64-unknown-linux-gnu.bin"
    } else {
        return Err(io::Error::other(
            "No binary for this platform. Build from source with cargo install --locked --git https://github.com/ducan-ne/unvite unvite",
        ));
    };
    let digest = CHECKSUMS
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once("  ")?;
            (name == asset).then_some(hash)
        })
        .ok_or_else(|| io::Error::other("missing release checksum"))?;
    let cache = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".cache")))
        .ok_or_else(|| io::Error::other("Cannot locate user cache directory"))?;
    let dir = cache.join("unvite").join(VERSION).join(asset);
    let bin = dir.join("unvite");
    if !bin.is_file() {
        fs::create_dir_all(&dir)?;
        fetch(&dir, asset, digest)?;
    }
    Err(Command::new(bin).args(env::args_os().skip(1)).exec())
}
