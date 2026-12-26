# gpui_renderer_wgpu for Phlow

This is a modified copy of [gpui_renderer_wgpu 0.3.0](https://crates.io/crates/gpui_renderer_wgpu/0.3.0)
from the [GPUI repository](https://github.com/zed-industries/gpui), commit
`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, path `crates/gpui_renderer_wgpu`. It keeps the
original Apache-2.0 licence, which is in [LICENSE-APACHE](LICENSE-APACHE).

## What Phlow changed

- `src/wgpu_staging.rs` is new. It is a pool of up to 8 MiB of staging buffers that are
  mapped again once the GPU has finished with them.
- `src/wgpu_atlas.rs` writes BGRA uploads of 512 KiB or more straight into that pool. Smaller
  uploads, RGBA atlases, the web, and uploads that do not fit in the pool still use
  `Queue::write_texture`. Regression tests are at the end of the file.
- `src/wgpu_live.rs` is new. It shows Phlow's live pictures (`crates/phlow-live`, explained in
  `docs/live-pictures.md`) and has their tests at the end. It is hooked in at five places:
  `src/wgpu_atlas.rs` answers a reserved image id with a made-up tile; `src/wgpu_renderer.rs`
  has the pictures drawn before its own pass, takes the texture of a made-up tile from them,
  and polls the card after some were freed; `vs_poly_sprite` in `src/shaders.wgsl` stretches
  the whole texture over the place of a made-up tile.
- `src/wgpu_context.rs` asks for card memory in blocks of 4 MiB. Otherwise wgpu takes up to
  64 MiB at once, and one small cover in a block keeps all of it after a scene has gone.
- `src/gpui_renderer_wgpu.rs` declares the new modules.
- `Cargo.toml` adds `phlow-live` and leaves out the benchmark, its `criterion` dependency and settings that only
  matter for publishing.

The other source files are unchanged. To update, copy the new release over this folder and
apply those changes again, or remove the folder and its `[patch.crates-io]` entry to go back
to the published crate.

## Tests

Most of these tests need a GPU or a software Vulkan driver. The published crate omits
the upstream font fixtures that its text tests embed at compile time. To run just
the atlas and live picture tests, use a temporary workspace with that test module excluded. Run
these commands from the Phlow root on Linux. They leave the source tree unchanged.

```bash
set -eu
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cp -R vendor "$scratch/"
cp Cargo.lock "$scratch/"
ln -s "$PWD/crates" "$scratch/crates"
sed -e 's|^members = .*|members = ["crates/*", "vendor/gpui_renderer_wgpu"]|' \
    -e '/^exclude = /d' Cargo.toml > "$scratch/Cargo.toml"
sed -i '/^#\[cfg(test)\]$/,$d' "$scratch/vendor/gpui_renderer_wgpu/src/cosmic_text_system.rs"
cargo test --manifest-path "$scratch/Cargo.toml" --release -p gpui_renderer_wgpu \
    --features gpui/bench-support --lib -- wgpu_atlas::tests wgpu_live::tests --test-threads=1
```

The GPUI bench feature makes the headless renderer trait available to the tests.
