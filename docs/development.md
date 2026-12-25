# Development

    nix develop                    # Rust, Python, Node, SteamCMD, steam-run; or any Rust 1.80+ toolchain
    cargo run                      # http://127.0.0.1:7878
    cargo run -- --ui-dir crates/daemon/ui     # serve the page from disk, no rebuild after an edit

## Layout

    crates/daemon/src/            the manager (Rust, axum): storage, API, server install and console, gamemodes
    crates/daemon/modes/          what a new gamemode can start from: Blank, Practice, Surf, ... (mode.toml)
    crates/daemon/catalog.toml    the settings every gamemode has
    crates/daemon/ui/index.html   the whole page, embedded in the binary
    crates/daemon/src/s2.rs       reads CS2's own files (.vmdl_c, .vtex_c, ...); viewmodel.rs makes the preview from them
    crates/daemon/plugin/         the built in-game plugin, embedded in the binary
    plugin/CaptureThrows/         the in-game plugin (C#, CounterStrikeSharp)
    tests/                        server tests (Python, with a fake SteamCMD and server) and page tests (jsdom)

`docs/api.md` has the HTTP API, `docs/design-gamemodes.md` the plan behind the gamemodes.

## Tests

    cargo test
    cargo build && for t in server nixos capture preset playlist goto shutdown open update; do python3 tests/server/${t}_flow.py target/debug/cs2-manager; done

Run the server tests one after another, or `server_flow.py` on its own: it checks that no server process is left. The page
tests need jsdom (`npm i jsdom`); the usage line is at the top of each file in `tests/ui`.

## The plugin

    nix develop .#plugin -c dotnet build -c Release plugin/CaptureThrows

A Release build also replaces the copy the manager embeds (`crates/daemon/plugin/CaptureThrows.dll`). Raise `ModuleVersion`,
then commit both: a unit test fails when they differ.

## Windows exe

    scripts/build-windows.sh       # dist/cs2-mgr.exe, built on Linux with Nix

## Releasing

Raise `version` in `Cargo.toml` (always `1.2.3`), run `cargo build` so `Cargo.lock` follows, commit and push to `main`.
`.github/workflows/release.yml` then tests and builds `cs2-mgr.exe` on Windows, starts it once and publishes it as release
`v<version>`, with notes made from the commits (edit them on GitHub if you like). A push that does not change the version
publishes nothing. When it fails, nothing is published: see the Actions tab, fix it and push again, or press **Re-run jobs**.

Managers with a lower version show "New version" within 6 hours; on Windows they offer to install it. For that the file has to
be called `cs2-mgr.exe`, and `repository` in `Cargo.toml` has to be the project's GitHub page.
