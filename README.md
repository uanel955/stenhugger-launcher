# Stenhugger

A small Minecraft: Java Edition launcher for Windows. One .exe file, no ads, no server and no browser inside. The app is in Danish.

**NOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.**

Website: https://stenhugger.vercel.app/

- Every instance has its own version, mods, worlds and memory limit.
- Find, add and update mods, shaders and resource packs from Modrinth.
- Fabric or Forge, chosen for each instance. Mods can be filtered to client-only ones.
- Presets show what they change, and can be turned off again.
- The launcher takes a backup before it changes mods, turns a preset on or off, or restores an older version.
- Clone an instance, or export it as `.mrpack`.

You need to sign in with a Microsoft account that owns Minecraft: Java Edition to play. You enter your password only on Microsoft's own page.

There is no public download yet. Sign-in is waiting for approval from Microsoft.

## Privacy

Stenhugger has no server and collects nothing. The [privacy policy](PRIVACY.md) lists every service it connects to, and why.

## Files and uninstalling

Your data is in `%APPDATA%\.stenhugger`, next to `.minecraft` (set `STENHUGGER_HOME` to move it). If you let it add itself to the Start menu, the program is in `%LOCALAPPDATA%\Programs\Stenhugger`.

To uninstall, delete the .exe, that program folder, the shortcut in the Start menu and `.stenhugger`. The last one also holds your worlds, so save the ones you want to keep. If something goes wrong, look in `fejl.log` in the same place.

## Code signing policy

Releases are not signed yet. The plan is to use free code signing provided by [SignPath.io](https://about.signpath.io), with a certificate by [SignPath Foundation](https://signpath.org). This section will say so when it is in use.

- Committer, reviewer and approver: [uanel955](https://github.com/uanel955)
- Changes from anyone else are reviewed before they are merged.
- Only files built by [GitHub Actions](.github/workflows/release.yml) from the source in this repository are signed, and every release is approved by hand.
- [Privacy policy](PRIVACY.md)

## Building

Everything is Rust, and the interface uses egui. Comments in the code are in Danish.

    cargo build --release
    cargo test
    cargo test --test live -- --ignored

- `src/engine.rs`: everything the launcher can do. The other modules are its parts.
- `src/app.rs`, `src/wizard.rs` and `src/theme.rs`: the interface.
- `src/forge.rs`: installs Forge, with its own installer where there is one.
- `src/update.rs`: signed updates of the launcher itself.
- `src/selftest.rs`: walks through every page and saves pictures. Not part of the finished program.
- `tests/unit.rs` needs no network. `tests/live.rs` talks to Mojang, Fabric, Modrinth and Microsoft.
- `tools/licenser.py`: collects the licences of the packages used. Run it when `Cargo.lock` changes.

If you publish your own version, use your own Microsoft app registration (`CLIENT_ID` in `src/engine.rs`) and your own update address and key (`src/update.rs`).

The small FPS and CPS mod in `assets` is our own. Its settings are in Mod Menu. Its source is in `mod`, and `mod/byg.py` builds it with a JDK.

## Publishing an update

1. Raise the version in `Cargo.toml`, and push a tag with the same number, such as `v1.0.0`. GitHub then builds the program.
2. Download it with `gh run download --name Stenhugger` (`Stenhugger-signed` once signing is in use).
3. `python tools/udgiv.py Stenhugger.exe` makes and checks the files. Add `--udgiv` to put them on GitHub.

The launcher only accepts updates signed with the publisher's private key, which is not in this project. `tools/proev_opdatering.py` tests the whole update.

## Licence

Copyright (C) 2026 uanel955. Stenhugger is free software under the [GNU General Public License v3.0](LICENSE), without any warranty. The packages it uses have their own licences, listed in [assets/licenser.txt](assets/licenser.txt).
