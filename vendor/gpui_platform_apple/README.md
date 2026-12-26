# gpui_platform_apple for Phlow

This is a modified copy of [gpui_platform_apple 0.3.0](https://crates.io/crates/gpui_platform_apple/0.3.0)
from the [GPUI repository](https://github.com/zed-industries/gpui), commit
`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, path `crates/gpui_platform_apple`. It keeps the
original Apache-2.0 licence, which is in [LICENSE-APACHE](LICENSE-APACHE).

## What Phlow changed

- `build.rs` finds `gpui` through Phlow's own workspace, and asks which system it builds for
  when it runs instead of when it is compiled. So the Mac build can be checked on Linux:

  ```bash
  cargo check -p phlow-live --example proof --target aarch64-apple-darwin
  ```

  All of Phlow cannot be checked there: the C code of `ring` needs the headers of a Mac.
- `src/metal_live.rs` is new. It shows Phlow's live pictures (`crates/phlow-live`, explained in
  `docs/live-pictures.md`). They are drawn with wgpu on GPUI's own Metal device and command
  queue, set up on another thread when the first picture is wanted. It is hooked in at three
  places: `src/metal_atlas.rs` answers a reserved image id with a made-up tile, and
  `src/metal_renderer.rs` has the pictures drawn before its own pass and takes the texture of
  a made-up tile from them. The Metal shaders are unchanged.
- `src/metal_renderer.rs` makes its command queue with room for 4096 unfinished command buffers,
  which is wgpu's own limit, in place of 64. wgpu takes two for each pass, and Metal would hang
  the app when none is left.
- `src/metal_renderer.rs` draws images that let nothing through without blending, up to a pixel
  before their round corners, so that the GPU leaves out what they hide. Every live picture is
  such an image, and so is any other of more than 512 pixels whose alpha is full, which
  `src/metal_atlas.rs` notes when it is uploaded. The result is the same to the bit; tests in
  `src/metal_renderer.rs` compare the two ways. This folder is not a member of the workspace, so
  to run them take it out of `exclude` in Phlow's `Cargo.toml`, add it to `members`, and
  without Apple's Metal compiler:

  ```bash
  cargo test -p gpui_platform_apple --lib --features runtime_shaders,test-support metal_renderer
  ```

- `src/gpui_platform_apple.rs` declares the new module.
- `Cargo.toml` adds `phlow-live` and makes `cbindgen` and `serde_json` ordinary build
  dependencies for the build script.

The other source files are unchanged. To update, copy the new release over this folder and
apply those changes again, or remove the folder and its `[patch.crates-io]` entry to go back
to the published crate.
