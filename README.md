<p align="center">
  <img src="docs/images/rexplorer-logo.png" alt="Rexplorer logo" width="144">
</p>

<h1 align="center">Rexplorer</h1>

<p align="center">
  A Windows file manager built in Rust, with tabs, customizable appearance, and an integrated AI assistant.
</p>

<p align="center">
  <a href="README.md">English</a> | <a href="README_RU.md">Русский</a>
</p>

<p align="center">
  <a href="https://github.com/z7413130-a11y/Rexplorer/releases/latest"><img src="https://img.shields.io/github/v/release/z7413130-a11y/Rexplorer?label=release" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Rust-2021-8c4a31?logo=rust" alt="Rust 2021 edition">
  <img src="https://img.shields.io/badge/Windows-x64-0078d4" alt="Windows x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-2da44e" alt="MIT license"></a>
  <a href="https://github.com/z7413130-a11y/Rexplorer/releases"><img src="https://img.shields.io/github/downloads/z7413130-a11y/Rexplorer/total?label=downloads" alt="Total GitHub Releases downloads"></a>
</p>

<p align="center">
  <strong><a href="https://github.com/z7413130-a11y/Rexplorer/releases/latest">Download the latest release for Windows</a></strong>
  · <a href="https://github.com/z7413130-a11y/Rexplorer/releases/tag/v0.1.0">What’s new in 0.1.0</a>
</p>

<p align="center">
  <img src="docs/images/home.png" alt="Rexplorer Home with tabs, quick access, and favorites" width="1100">
</p>

## Features

| Area | What you can do |
| :--- | :--- |
| Navigation | Open folders in tabs, go back or forward, and jump to a folder from the address bar. Use Home for recent and favorite items and This PC to browse drives. Pin folders and customize shortcuts in the sidebar. |
| Search and views | Search for files and folders, sort by name, date, size, or type, and group items by criteria such as date or file type. Switch between icon sizes, List, Details, Tiles, and Content. Date groups in Downloads can be collapsed. |
| File management | Create and rename items, copy paths, copy and move files, and drag files between folders inside Rexplorer. Check file and folder properties and review operations in Activity History. |
| Windows integration | Browse drives and their available space, open files in their associated apps, and send files to the Windows Recycle Bin. |
| Personalization | Choose Dark, Light, Midnight Blue, OLED Black, Cream Vanilla, or Sage Green. Adjust Acrylic blur, transparency, corner rounding, interface scale, and animations. Use an accent color drawn from your desktop wallpaper and optionally tint the top bar. |
| Languages | Switch the interface between English and Russian in Settings. |

### Screenshots

| This PC and drives | View options |
| :---: | :---: |
| <img src="docs/images/this-pc.png" width="510" alt="This PC showing drives and available space"> | <img src="docs/images/view-options.png" width="330" alt="View menu with icon sizes, list, details, tiles, and content"> |

<details>
<summary>Settings and About</summary>

<p><img src="docs/images/settings-about.png" alt="Settings sidebar and the About page for Rexplorer 0.1.0" width="800"></p>

</details>

## Rexplorer AI Beta

Open the AI side panel to chat with a model and work with files from the current folder. Search in natural language, find duplicates or large files, and preview proposed organization or batch renaming before applying changes. Attach supported text files and images to a chat with a compatible model, or ask for a summary of a supported document. PDF text extraction requires Poppler or Xpdf’s `pdftotext` on your `PATH`.

<p align="center">
  <img src="docs/images/ai-panel.png" alt="Rexplorer AI Beta open beside the Home page" width="800">
</p>

Enable the assistant under **Settings → AI** and choose a provider. Presets include OpenAI (ChatGPT), Google Gemini, DeepSeek, Groq, OpenRouter, VibeAPI, and local Ollama. With **Custom API**, enter an OpenAI-compatible base URL and model ID. Hosted providers may require your own API key. Rexplorer stores saved keys locally using Windows DPAPI. When you send content for analysis or attach it to a message, the selected model receives that content.

## Install on Windows

1. Open the [latest release](https://github.com/z7413130-a11y/Rexplorer/releases/latest).
2. Under **Assets**, download the Windows x64 installer. For 0.1.0, the file is named `Rexplorer-0.1.0-Setup.exe`.
3. Run the installer, follow the wizard, and open **Rexplorer** from the Start menu.

## Build from source

On Windows, install [Rust with rustup](https://rustup.rs/) using the MSVC toolchain, [Git](https://git-scm.com/downloads/win), and [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the **Desktop development with C++** workload and a Windows SDK. Cargo fetches dependencies, including the FastFrame title bar from Git.

```powershell
git clone https://github.com/z7413130-a11y/Rexplorer.git
cd Rexplorer
cargo build --release --locked
```

Run `target\release\rust-explorer.exe`. [Inno Setup](https://jrsoftware.org/isinfo.php) is used to package the release installer and is only needed when packaging your own installer.

## Technology

- **Rust** (2021 edition) for application and file-management logic.
- **egui 0.36.2** and **eframe 0.36.2** for the desktop interface.
- **Windows API** for native shell integration and window effects.
- **Inno Setup** for the Windows installer.

## Feedback and development

Report bugs or suggest improvements in [GitHub Issues](https://github.com/z7413130-a11y/Rexplorer/issues). For a bug report, include the Rexplorer version, your Windows version, steps to reproduce, and what you expected to happen.

Rexplorer is in active development. Follow [GitHub Releases](https://github.com/z7413130-a11y/Rexplorer/releases) for updates to functionality, stability, and performance.

## License

Rexplorer is released under the [MIT License](LICENSE).
