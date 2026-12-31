//! What a build is for.

use std::path::Path;

use rolldown::InputItem;

/// What unvite does with the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Serves it, and sends each change to the page.
    Dev,
    Build,
}

/// Where the code of a build runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The pages of the app.
    Client,
    /// A Worker of Cloudflare.
    Server,
    /// A script in the browser that no page of the app loads, such as the background of an
    /// extension.
    Script,
    /// A web worker of a page.
    Worker,
}

/// One build of the app.
pub struct Target<'a> {
    pub side: Side,
    /// Its name in unvite.toml.
    pub environment: &'a str,
    pub input: Vec<InputItem>,
    pub out_dir: &'a Path,
}
