<p align="center">
  <img src="src-tauri/icons/icon.png" alt="Cerebelo" width="96" />
</p>

<h1 align="center">Cerebelo</h1>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/open%20source-Apache%202.0-brightgreen" alt="Open source, Apache 2.0" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License Apache 2.0" /></a>
</p>

Cerebelo is a lightweight desktop Markdown notes app built with Tauri, Vue, and TypeScript. Notes remain regular `.md` files in a folder you choose, so they can be opened by other editors and tools.

<p align="center">
  <img src="docs/screenshot.jpg" alt="Cerebelo: notes list, Markdown editor, preview, and agent panel" width="100%" />
</p>

## Features

- Open a folder as a notes workspace
- Create, edit, search, and delete Markdown files
- Tags, priority, and status stored in YAML frontmatter; full-text search uses a rebuildable SQLite index in `.cerebelo/`
- Automatic saving while editing
- Split Markdown editor and preview, powered by [md-editor-v3](https://imzbf.github.io/md-editor-v3/en-US)
- Markdown formatting, tables, code blocks, diagrams, and formulas
- Light, dark, and native system themes, plus configurable editor font, size, and accent color
- Your workspace choice is remembered on this device

Nested folders are scanned. Directories whose name starts with `.`, and `node_modules`, are skipped.

## Development

Install the prerequisites for [Tauri 2](https://tauri.app/start/prerequisites/), then run:

```sh
npm install
npm run tauri dev
```

## Build an installer

Run this on the target operating system:

```sh
npm run tauri build
```

Tauri is configured to produce its supported bundle formats for macOS, Windows, or Linux. Native installers must be built on the corresponding operating system.

Pushing a `v*` tag or manually starting the **Desktop installers** workflow builds a macOS DMG, Windows MSI/NSIS installers, and Linux DEB/AppImage packages, then publishes them as workflow artifacts.

## Contact

- Instagram: [@ydkira](https://instagram.com/ydkira)
- X: [@ydkmoonx](https://x.com/ydkmoonx)
