# Stenhugger

En let Minecraft-launcher til Windows. Én .exe-fil, ingen reklamer, ingen server og ingen browser indeni.

- Hver instans har sin egen version, sine egne mods, verdener og sin egen hukommelse.
- Mods, shaders og ressourcepakker findes, tilføjes og opdateres fra Modrinth.
- Presets viser, hvad de ændrer, og kan slås fra igen.
- Launcheren tager selv en kopi, før den ændrer mods eller indstillinger. De ligger under Tidligere versioner.
- Instanser kan klones og eksporteres som `.mrpack`.

Man skal logge ind med en Microsoft-konto, der ejer Minecraft: Java Edition, for at spille. Adgangskoden skrives kun på Microsofts egen side.

Data ligger i `%USERPROFILE%\.stenhugger` (kan flyttes med `STENHUGGER_HOME`). Går noget galt, står det i `fejl.log` samme sted.

## Koden

Alt er Rust. Brugerfladen er lavet med egui.

- `src/engine.rs`: alt, launcheren kan gøre. De andre moduler er dens dele.
- `src/app.rs`, `src/wizard.rs` og `src/theme.rs`: brugerfladen.
- `src/selftest.rs`: går alle sider igennem og gemmer billeder. Er ikke med i den færdige udgave.
- `tests/unit.rs`: prøver uden net. `tests/live.rs`: prøver mod Mojang, Fabric, Modrinth og Microsoft.
- `tests/golden/launch.json`: kommandolinjer, som launcheren skal ramme præcist.
- `tools/licenser.py`: samler licenserne for de pakker, programmet bruger. Kør den, når `Cargo.lock` ændrer sig.

    cargo build --release
    cargo test
    cargo test --test live -- --ignored

GitHub bygger og prøver hver ændring på Windows. Den færdige fil ligger under kørslens "Artifacts".

## Udgiv en opdatering

1. Hæv versionsnummeret i `Cargo.toml`, og byg den færdige udgave.
2. `python tools/udgiv.py Stenhugger.exe` laver og kontrollerer filerne. Med `--udgiv` lægges de på GitHub.

Launcheren ser efter en nyere udgave, når den åbner, og viser en knap. Den tager kun imod udgaver, der er underskrevet med nøglen i `~/.stenhugger-noegle`. Hav en kopi af den et sikkert sted: uden den kan ingen få flere opdateringer. `tools/proev_opdatering.py` prøver det hele af.

Ikke et officielt Minecraft-produkt. Ikke godkendt af eller tilknyttet Mojang eller Microsoft.
