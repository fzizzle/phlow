# Contributing to Phlow

Bug reports, ideas and pull requests are welcome. For a larger change, please open an issue first, so that we can agree on it before you spend the time. The [roadmap](docs/roadmap.md) shows what is planned, and [known issues](docs/known-issues.md) is a good place to find a first task.

## Building and testing

The [README](README.md#install) lists what a build needs. The tests also need `ffmpeg`, and on Linux `pipewire`, `wireplumber` and a Vulkan driver (Mesa's software driver is enough).

```sh
cargo run --release -p phlow-app -- --library /path/to/music --data /tmp/phlow-try
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

`--data` keeps a trial run apart from your own library. `--mute` runs without sound. The tests are silent, use made-up music and never touch your own library, settings or sound devices. [qa/README.md](qa/README.md) describes the checks that take pictures and measure speed.

## Sending a change

- Add a test when you fix a bug or change behaviour.
- For a change that can be seen, add a picture of before and after. Please use music and covers that may be shown in public.
- Phlow aims to be smooth at high refresh rates and light on weak computers. If a change touches drawing, say how you checked its cost.
- New dependencies need a licence that [deny.toml](deny.toml) allows.

By contributing you agree that your work is published under Phlow's licence, GPL-3.0-or-later, or under the Apache License 2.0 for changes in `vendor/`.
