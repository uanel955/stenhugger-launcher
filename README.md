# Stenhugger i Rust

En Minecraft-launcher uden browser og webdele. Brugerfladen er lavet med egui, og resten er almindelig Rust.

- `src/engine.rs`: alt, launcheren kan gøre. De andre moduler er dens dele.
- `src/catalog.rs`: find, tilføj og opdatér mods, shaders og ressourcepakker fra Modrinth.
- `src/app.rs` og `src/theme.rs`: brugerfladen.
- `src/selftest.rs`: går alle sider igennem og gemmer billeder. Er ikke med i den færdige udgave.
- `tests/unit.rs`: prøver uden net. `tests/live.rs`: prøver mod Mojang, Fabric, Modrinth og Microsoft.
- `tests/golden/launch.json`: kommandolinjer fra Electron-udgaven, som denne skal ramme præcist.

Data ligger i `%USERPROFILE%\.stenhugger` i samme format som i Electron-udgaven. Kør ikke de to udgaver samtidig.

GitHub bygger og prøver hver ændring. Den færdige fil ligger under kørslens "Artifacts".

Ikke et officielt Minecraft-produkt. Ikke godkendt af eller tilknyttet Mojang eller Microsoft.
