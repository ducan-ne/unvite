# Contributing to unvite

Use the Rust version in [rust-toolchain.toml](rust-toolchain.toml). Install dependencies in each example directory with `bun install` before running integration tests.

```sh
cargo test
cargo clippy --all-targets
```

## Source layout

| Path in `src/` | Responsibility |
|---|---|
| `config/`, `env.rs`, `options.rs` | `unvite.toml`, `.env` files, and the options of Rolldown that they become |
| `dev/`, `web/` | The dev server: Rolldown's `rolldown_dev`, updates, the proxy, HTTPS |
| `page.rs`, `html.rs`, `spa.rs`, `manifest.rs` | The HTML files, `public/`, the service worker, the manifest |
| `css/`, `styles.rs` | Lightning CSS, Sass, CSS modules, Tailwind CSS, and the stylesheet of each chunk |
| `assets.rs`, `files.rs`, `workers.rs`, `wasm.rs`, `glob.rs`, `resolve.rs` | What an import can ask for |
| `react.rs`, `routes.rs`, `start/`, `solid/`, `stylex.rs`, `mdx/`, `svg.rs`, `static_copy.rs` | The plugins |
| `lua/` | Custom Lua plugins |

## Publishing

Update the version in the root manifest and lockfiles, then push the matching `vX.Y.Z` tag. The [release workflow](.github/workflows/release.yml) builds and smoke-tests both binaries before publishing them to GitHub Releases.

Once the release is live, run `sh launcher/package.sh` to pin the GitHub asset digests in the crates.io package. Test the staged launcher with an empty cache before running `cargo publish --locked --manifest-path launcher/target/crate/Cargo.toml`.
