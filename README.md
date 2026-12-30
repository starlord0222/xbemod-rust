# xbeMod

Fast, modular Clash of Clans automation written in Rust for **MuMu Player 12** and **BlueStacks 5** (`1080x760 @ 160 dpi`), with an `egui` desktop GUI and headless CLI mode.

> Developed and written with **Google Gemini** AI assistance.
>
> **Note:** External Pull Requests are **not accepted** (see [CONTRIBUTING.md](CONTRIBUTING.md)). Feel free to fork for your own use (`GPL-3.0-or-later`).

## Support / Donate

xbeMod is free and open-source (`GPL-3.0-or-later`). If it helps your farm, consider supporting development:

- **International (PayPal):** https://www.paypal.com/ncp/payment/Z774L28DTKM5E
- **Indonesia (Saweria):** https://saweria.co/xbebenk

## Features

- **Attack & SmartFarm**: SmartFarm & CSV attack scripts, automated Hero/Spell deployment, EBO checks, and `ReturnHome` loot OCR.
- **Auto-Upgrade**: Buildings, Heroes, Walls, Laboratory, Blacksmith (Ore-aware), Pet House, Builder/Lab Potions, Builder Apprentice, and Goblin Builder guard.
- **Home Village**: Auto zoom-out & centering across sceneries, collector harvest, Clan Castle Treasury collect, Boost Super Troop, Gembox & obstacles clearing, Achievements, Daily Bonus, and Free Magic Items.
- **Builder Base 2.0**: Boat switching, collect / Elixir Cart / Clock Tower boost, Master Builder & Star Lab upgrades, and BB attacks.
- **Clan Capital & Clan Games**: Automated Raid Weekends with dynamic deploy planning, plus Clan Games challenge picking, purging, and score tracking.
- **Clan & Multi-Account**: Request & Donate, Supercell ID rotation (1–16 accounts), isolated per-profile `Logs/`, and multi-instance locks.
- **GUI, Vision Tester & Alerts**: Desktop studio UI with live preview, grouped Vision Tester, Discord webhook notifications, and self-contained embedded assets.

## Requirements

- **Windows 10/11**
- **MuMu Player 12** or **BlueStacks 5** (`1080x760 @ 160 dpi`, English in-game language)
- Rust MSVC toolchain (see `rust-toolchain.toml`) only if building from source

## Download

Download the standalone `xbemod.exe` from **[GitHub Releases](https://github.com/xbebenk/xbemod-rust/releases/latest)**:

1. Put `xbemod.exe` in its own folder (templates, OCR fonts, and `minitouch` are embedded).
2. Double-click `xbemod.exe` or run `xbemod.exe gui` (`Profiles/` and `Logs/` are created automatically).
3. *(Optional)* Verify `SHA256SUMS.txt` if Windows SmartScreen prompts on an unsigned binary.

## Quick Start (From Source)

```powershell
cargo run --release -- gui
```

Headless mode:

```powershell
cargo run --release -- --profile MyVillage run
```

## Documentation

- **[GUIDE.md](GUIDE.md)** — Setup, configuration, CLI usage, and troubleshooting
- **[CHANGELOG.md](CHANGELOG.md)** — Release history and recent updates
- **[docs/README.md](docs/README.md)** & **[docs/PROJECT_STATUS.md](docs/PROJECT_STATUS.md)** — Architecture and internal notes


## Translations & Credits

- **Russian (`ru`)**: [@Hit1ove](https://github.com/Hit1ove) ([Issue #4](https://github.com/xbebenk/xbemod-rust/issues/4))

## License & Disclaimer

Licensed under **`GPL-3.0-or-later`** — see [`LICENSE`](LICENSE). Distributed binaries or forks must keep source code open under the same license and retain original copyright notices.

This software is provided as-is without warranty, for personal automation use. Use at your own risk.