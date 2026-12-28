# Contributing

Thanks for helping. Bug reports, tests on hardware you own, and pull
requests are all welcome.

## Ground rules

These keep Omniput safe to run with a keyboard's worth of secrets going
through it. Pull requests that break them can't be merged.

- **Never log, store or send input** anywhere but the active target. Log
  messages name events, never keys.
- **No network access**, telemetry or update checks.
- **Least privilege.** New rights need a reason, written into the
  permissions table in [SECURITY.md](SECURITY.md).
- **Your own code.** Don't paste code from other projects. New dependencies
  must be licensed compatibly with MIT OR Apache-2.0; say which license in
  the pull request.

## Layout

| Path | What |
|---|---|
| `crates/omniput-core` | the switching logic, key tables and HID reports; no OS code, fully unit-tested |
| `crates/omniput` | the program: command line, plus `platform/linux`, `platform/win` and `platform/macos` |
| `spikes/` | small programs that check whether an OS can act as a Bluetooth keyboard at all |
| `packaging/` | scripts for the `.deb` and `.rpm` packages |
| `assets/logo` | the logo and icons |

[DESIGN.md](DESIGN.md) explains how the pieces fit.

## Build and check

Rust 1.92 or later.

    cargo build
    cargo test
    cargo fmt --check
    cargo clippy --all-targets -- -D warnings

GitHub Actions runs the same on Linux, Windows and macOS for every pull
request.

### Cross-building the Windows program from Linux

    cargo install cargo-zigbuild      # also needs zig on PATH
    rustup target add x86_64-pc-windows-gnu
    cargo zigbuild --release --target x86_64-pc-windows-gnu -p omniput

Cross builds have no icon embedded unless a Windows resource compiler is
installed; the release builds on Windows do.

### Linux packages

    cargo install cargo-deb cargo-generate-rpm
    cargo build --release -p omniput
    cargo deb -p omniput --no-build
    cargo generate-rpm -p crates/omniput

## Testing on hardware

Automated tests can't use Bluetooth. Changes to anything under `platform/`
need a run on real hardware: [docs/manual-testing.md](docs/manual-testing.md)
lists what to check. Say in the pull request what you tested it with
(operating systems on both sides, and the Bluetooth adapter if you know it).

When sharing logs, remove computer names you'd rather keep private. Logs
never hold keys.

## Pull requests

- Small, focused commits with messages that say why.
- Add or update tests in `omniput-core` for any change to switching rules.
- Update the docs when behavior, commands or permissions change.

## Releases

Maintainers tag `vX.Y.Z` on `main`; GitHub Actions builds the Windows
`.exe`, the Linux `.deb` and `.rpm`, and SHA-256 sums (no macOS files until
Omniput runs on a Mac as the main computer),
and attaches them to a draft release for review.
