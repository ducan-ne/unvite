//! What the dev engine needs, over what unvite.toml says.

use rolldown::{BundlerOptions, CodeSplittingMode, SourceMapType};
use rolldown_common::{DevModeOptions, Either, InlineConstOption};

pub fn apply(options: &mut BundlerOptions) {
    options.minify = None;
    // The names of the chunks are for the cache of the browser.
    if !matches!(options.code_splitting, Some(CodeSplittingMode::Bool(false))) {
        options.code_splitting = Some(CodeSplittingMode::Bool(true));
    }
    // Vite has these names too, whatever the config says.
    options.entry_filenames = Some("assets/[name].js".to_string().into());
    options.chunk_filenames = Some("assets/[name]-[hash].js".to_string().into());
    options.asset_filenames = Some("assets/[name]-[hash][extname]".to_string().into());
    options.sourcemap = Some(SourceMapType::File);
    // The engine keeps the files in memory.
    options.clean_dir = Some(false);
    // As in Vite: https://github.com/vitejs/vite/issues/21843
    options.optimization.get_or_insert_default().inline_const =
        Some(InlineConstOption::Bool(false));
    // The client of Vite has the runtime.
    options.experimental.get_or_insert_default().dev_mode =
        Some(DevModeOptions { implement: Some(String::new()), lazy: Some(true), hot_update: None });
    if let Some(Either::Right(jsx)) = &mut options.transform.get_or_insert_default().jsx {
        jsx.refresh = Some(Either::Left(true));
    }
}
