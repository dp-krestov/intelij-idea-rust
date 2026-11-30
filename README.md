<div align="center">

# Ferrite IDE

**A lightweight Java IDE written in Rust — the look and feel of IntelliJ IDEA in ~80 MB of RAM.**

English | [Русский](README.ru.md)

[![Support the project on Boosty](https://img.shields.io/badge/Boosty-Support%20the%20project-F15F2C?style=for-the-badge)](https://boosty.to/dpkrestov/donate)

</div>

![AI agent in Ferrite IDE](docs/screenshots/agent.png)

Ferrite shows Java errors **while you type**, before you ever press Run, builds Gradle and Maven projects,
creates Minecraft mods and plugins from official templates, and has a built-in **AI agent** that works with
any API you choose — and only touches your code with your permission. It starts instantly and idles at 0% CPU.

> [!WARNING]
> **The project is still raw — early alpha.** Expect bugs, rough edges and missing features; things may change
> without notice. Please don't rely on it for important work yet, and report problems in [Issues](../../issues).

> Ferrite is an independent project and is not affiliated with JetBrains. IntelliJ IDEA is a trademark of JetBrains s.r.o.

## Features

### Editor
- IntelliJ IDEA 2025.3 New UI layout (Islands Dark/Light themes loaded from the real theme files), crisp
  DirectWrite text rendering on Windows, JetBrains Mono / Inter fonts.
- **Errors before running**: instant syntax check in Rust plus a background `javac` pass on the *unsaved*
  text — unknown symbols, type errors, missing `;`, all at once. Squiggles, gutter marks, Problems window (Alt+6), F2 / Shift+F2.
- Multi-cursor editing, smart selection (Ctrl+W), line moves, comment toggling, find & replace with regex.
- Code completion with CamelHumps and live templates (`psvm`, `sout`, `fori`…), go to definition, find in files.
- Search Everywhere (Shift Shift), Run Anything (Ctrl Ctrl), minimap, rainbow brackets (optional).

### AI agent (any API)
- Chat panel on the right, like AI Assistant. Works with **Anthropic (Claude)**, **OpenAI**, **Google Gemini**,
  **OpenRouter**, **DeepSeek**, local **Ollama** / **LM Studio** — or any OpenAI-compatible endpoint. Base URL, key and model are yours to set.
- The agent reads, searches and edits files, and **drives the IDE**: runs Gradle/Maven tasks (`build`, `runClient`, `test`…),
  runs the program like the ▶ button, checks files for errors, reads the Run console, opens files.
- **Nothing happens without your permission** by default: every read, edit and command is shown first
  (edits as a diff) with *Allow* / *Deny*. Auto-approval can be enabled separately for reads, edits and commands.

### Build tools
- Gradle and Maven tool window: tasks by group, run on double-click, built JARs, project JDK passed as `JAVA_HOME`.
- Plain `javac` projects need no build system at all.
- Run console with **stdin** — type right into the console like in IntelliJ.

### Minecraft
- **New Project → Minecraft**: Mod (**Fabric**, **NeoForge**, **Forge**) or Plugin (**Paper**) for the Minecraft version you pick.
  Official templates are downloaded and set up with your mod id, package and class; Gradle/Maven wrappers are included,
  so nothing has to be installed. The first build downloads Minecraft and libraries.
- Detects the mod loader and the required Java version and offers the right JDK; `runClient`, `runServer`, `runDatagen`… in one click.

### Projects
- **Project Structure** (Ctrl+Alt+Shift+S): SDK, language level, output folder, source/test/resource/excluded folders,
  libraries, detected JDKs — applied to build, run and error checking.
- **Import from IntelliJ IDEA**: opening a folder with `.idea/` brings over the SDK, language level, source folders and libraries.
- New Project wizard: Java (no build system / Maven / Gradle), Empty Project, Minecraft.

## Screenshots

| Minecraft mod with the Gradle window | Project Structure |
|---|---|
| ![Minecraft mod](docs/screenshots/minecraft-mod.png) | ![Project Structure](docs/screenshots/project-structure.png) |

## Download

Get the latest build from [Releases](../../releases): unpack `ferrite-*-windows-x86_64.zip` and run `ferrite.exe`.
You need a JDK installed (17+, or the version your project needs) — Ferrite finds installed JDKs automatically.

## Build from source

Requires Rust (stable) and a JDK.

```bash
cargo build --release
./target/release/ferrite                # ferrite.exe on Windows
./target/release/ferrite path/to/project
```

- **Windows:** MSVC toolchain (Visual Studio Build Tools with C++). With only the GNU toolchain see [docs/windows-gnu.md](docs/windows-gnu.md).
- **Linux:** `cargo build --release` (OpenGL/X11/Wayland are loaded at runtime).
- Tests: `cargo test --workspace`.

## Why so little memory

- No JVM or Chromium inside the IDE: the UI is `egui` + OpenGL, a single ~10 MB binary.
- The compiler does not live in the IDE process — checks and builds are short external `javac`/Gradle/Maven processes.
- Repaints only on events (0% CPU when idle), lazy project tree, zero-copy lexer.
- Network (AI agent, templates) goes through the system `curl`; no TLS stack inside the IDE.

## Project layout

```
crates/
  ferrite-core/   logic without GUI (tested): lexer, error checking, completion, editor core,
                  build/run, Gradle/Maven, JDK detection, project settings, IntelliJ import,
                  new-project templates, AI agent
  ferrite-app/    GUI (egui/eframe): editor, tool windows, dialogs, themes, icons
patches/          small patches for egui (text gamma, glyph rasterizer hook)
```

## Support the project

Ferrite is free and open source. If it is useful to you, you can support development on Boosty:

**[boosty.to/dpkrestov/donate](https://boosty.to/dpkrestov/donate)**

## License

MIT — see [LICENSE](LICENSE). Bundled third-party assets (IntelliJ Platform icons and themes — Apache 2.0,
JetBrains Mono and Inter fonts — OFL) are listed in [NOTICE](NOTICE).
