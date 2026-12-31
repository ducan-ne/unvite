//! The route tree while the routes change.

use std::path::Path;

use anyhow::Result;

use crate::{
    routes::{RouteTree, tree_file},
    web::terminal,
};

/// Writes the tree if a change of the routes changes it. While a route has an error, the tree stays
/// as it is, so that the page can show the error and go on after it.
pub fn update_tree(root: &Path) -> Result<()> {
    let Err(error) = RouteTree::generate(root, Vec::new()) else {
        return Ok(());
    };
    if !tree_file(root)?.exists() {
        return Err(error);
    }
    let error = error.to_string();
    let error = error.lines().next().unwrap_or_default();
    terminal::warn(&format!("the route tree stays as it is: {error}"));
    Ok(())
}
