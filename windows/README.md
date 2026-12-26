# Espalier for Windows

The Mac app's port to Windows: Rust, drawn with GPUI. It shares the design,
the fonts, and the pinned git with the Mac app beside it.

## Building

Needs Rust's stable MSVC toolchain and Visual Studio's C++ build tools.

```powershell
windows/scripts/fetch-git.ps1
$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\espalier-build\target"
cd windows; cargo run -p espalier-app -- <repository>
cargo test --workspace
```

`CARGO_TARGET_DIR` keeps paths short enough for Microsoft's linker in a
checkout that's deep in folders.

## Packaging

`windows/scripts/package.ps1` makes a folder that runs as it is, its zip,
and, with [Inno Setup 6](https://jrsoftware.org/isinfo.php) installed, a
setup program that installs for the current user. They go to
`%LOCALAPPDATA%\espalier-build\package`, or `-OutputDir`. The version is in
`windows/Cargo.toml`.

They aren't signed. `-SignCommand` takes a script block that signs the file
it's given; without a signature Windows' SmartScreen warns about the
download.

## The crates

- `espalier-git`: runs git and reads what it says.
- `espalier-core`: what the views share that isn't drawn (graph, search).
- `espalier-github`, `espalier-ai`: GitHub's API and AI providers. Their
  tokens and keys are in Windows' Credential Manager.
- `espalier-proxy`: the proxy Windows' settings name for a URL.
- `espalier-syntax`: syntax colors.
- `espalier-theme`: colors, metrics, and type, copied from the Mac app's
  design system.
- `espalier-app`: the windows.
- `espalier-cli`: the `espalier` command line tool.

## Looking at a debug build

- `ESPALIER_DATA_DIR`: where the app's saved state goes.
- `ESPALIER_TEST_WINDOW=1`: opens on the leftmost screen, without focus.
- `ESPALIER_TEST_GITHUB`, `ESPALIER_TEST_AI`: folders of canned answers, so
  nothing goes over the network.
