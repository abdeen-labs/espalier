# Espalier for Windows

A Windows port of [Espalier](https://github.com/abdeen-labs/espalier), the
native Git client for the Mac. It's written in Rust and drawn with
[GPUI](https://www.gpui.rs), and shares the Mac app's design, fonts and pinned
version of Git.

> [!NOTE]
> **This port is a work in progress.** Expect rough edges and things that don't
> work yet. There's no Windows download so far, so you build it from source.

**Being ported**

- **Home:** the work in every repository, with Fetch All, Push All and watched folders
- **Command palette:** repositories, branches and commands from the keyboard
- **History:** a color-coded commit graph, a simple list, and commit search
- **Changes:** staging by file or line, discarding, amending and undoing commits
- **Diffs:** syntax colors, split view and images
- **Branches:** merge, squash, rebase and conflict resolution, plus stashes, tags and worktrees
- **Commits:** cherry-pick, revert, reset, squash and reorder
- **GitHub:** sign-in, pull requests and their checks
- **AI commit messages:** optional, with your own provider

**Build it:** see [`windows/README.md`](windows/README.md). The port's code is
all in [`windows/`](windows).

**Credit:** Espalier and its design are the work of
[abdeen-labs](https://github.com/abdeen-labs/espalier). This is a fork, under
the same [MPL 2.0](LICENSE) license. Everything below is the original README
for the Mac app.

---

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/readme/icon-dark.webp">
    <img src=".github/readme/icon-light.webp" alt="" width="128" height="128">
  </picture>
</p>

<h1 align="center">Espalier</h1>

<p align="center">
  A native Git client for the Mac, written in Swift. Keep track of your
  branches, stage individual lines, and clean up commits before you push.
</p>

<p align="center">
  <a href="https://espalier.abdeen.dev/download"><b>Download for Mac</b></a>
  &nbsp;&middot;&nbsp;
  <a href="https://espalier.abdeen.dev">Website</a>
  &nbsp;&middot;&nbsp;
  <a href="CHANGELOG.md">What's New</a>
</p>

<p align="center">
  Or with Homebrew: <code>brew install --cask abdeen-labs/tap/espalier</code>
</p>

<p align="center"><sub>Requires macOS 27 or later on Apple silicon. Free and open source under the MPL 2.0.</sub></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/readme/default-dark.webp">
    <img src=".github/readme/default-light.webp" alt="Espalier showing a repository's branch sidebar, color-coded commit graph, and selected commit diff">
  </picture>
</p>

## Features

- **Readable commit history.** Graph view draws each branch in its own color
  so merges and open branches are easy to follow, while Simple view gives you
  a plain list of commits. Search across commits, jump to any SHA, or compare
  ahead/behind counts between branches.
- **Line-by-line staging.** Stage whole files, hunks, or individual lines
  right in the diff, and discard changes you don't want. Supports unified and
  split diffs, syntax highlighting for 20+ languages, and four image diff
  modes (2-Up, Swipe, Onion Skin, and Difference).
- **Drag to rework history.** Squash, reorder, and cherry-pick commits by
  dragging them—no interactive rebase required. Espalier checks for conflicts
  before starting, tracks progress, and lets you Undo (⌘Z).
- **GitHub integration.** Sign in to GitHub.com or GitHub Enterprise to view
  open pull requests in the sidebar, check them out, monitor or re-run CI
  checks, and inspect push-protection secret blocks.
- **Bring-your-own-key AI.** Draft commit messages and resolve merge conflicts
  using OpenAI, Anthropic, Azure OpenAI, or a local model on your Mac. API
  keys stay in your Keychain, and nothing is sent unless you configure a
  provider.
- **Customizable interface.** Choose between two themes (Default and
  Frost), pick an accent color and a background tint, and match your Mac's
  light or dark appearance.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/readme/frost-dark.webp">
    <img src=".github/readme/frost-light.webp" alt="Espalier using the Frost theme" width="64%">
  </picture>
</p>

<p align="center"><sub>The Frost theme</sub></p>

## Building

Building Espalier takes Xcode 27. Espalier bundles its own copy of Git (with
Git LFS and Git Credential Manager) from desktop's
[dugite-native](https://github.com/desktop/dugite-native) releases. Install
the pinned build once:

```bash
scripts/fetch-git.sh
```

Then build the app in Xcode with the `Espalier` scheme, or from the command line:

```bash
xcodebuild -project Espalier.xcodeproj -scheme Espalier -configuration Debug -derivedDataPath DerivedData build
```

Run the tests from the package:

```bash
cd Packages/EspalierKit && swift test
```

## Credits

Espalier began as a port of [GitHub Desktop](https://github.com/desktop/desktop),
which is released under the MIT license, copyright GitHub, Inc. Desktop's test
suite and fixture repositories are the basis of many of Espalier's tests. The
bundled Git comes from [dugite-native](https://github.com/desktop/dugite-native).

Espalier is an independent project. It is not affiliated with, endorsed by, or
sponsored by GitHub, Inc. GitHub is a trademark of GitHub, Inc.

## License

Espalier is released by [Abdeen Labs](https://abdeen.dev) under the
[Mozilla Public License 2.0](LICENSE). Code and data from other projects keep their own
licenses, listed in [LICENSE-THIRD-PARTY](LICENSE-THIRD-PARTY).

Copyright 2026 Abdeen Industries

This Source Code Form is subject to the terms of the Mozilla Public License,
v. 2.0. If a copy of the MPL was not distributed with this file, You can
obtain one at https://mozilla.org/MPL/2.0/.
