# CS2//MGR

A Counter-Strike 2 toolbox that runs on your own PC: a playbook for your team's plays and lineups, and a practice server
that installs, runs and trains you on them.

<p>
  <a href="https://0rwx.com/"><picture>
    <source srcset="docs/img/ai-made-dark.svg" media="(prefers-color-scheme: dark)">
    <img src="docs/img/ai-made-light.svg" alt="AI:X, AI made" width="72">
  </picture></a>
</p>

**AI disclosure: AI MADE** (`AI:X` on the [0rwx](https://0rwx.com/) scale). See [below](#ai-disclosure).

![The playbook playing a B execute on Dust II: five players walk their routes while the smokes and a flash land](docs/img/demo.gif)

## What it does

**Playbook**
- Draw plays on the map: players, routes, grenades and a timeline you can play back. Click a route to reshape it; Ctrl+Z undoes.
- Record lineups, routes, skill jumps and boosts in the game with `/rec`, then import them with a click.
- See the real flight path and what a smoke, molotov, HE or flash covers.
- Share a play or a lineup as a code, or export the whole playbook as a file.

**Server**
- Installs and updates the CS2 dedicated server and starts it with one click.
- Gamemodes with settings you can change while it runs: Practice, Competitive, Surf, KZ, Prophunt and Versus, or make your own.
- Map lists with a Workshop browser, and map votes in game.
- Versus, 1v1 to 5v5, best of 1, 3 or 5: the players type `/ready`, the teams pick the maps from the list by picture (Workshop maps too) and a draw decides the order. Or let it draw the maps.
- Tournaments in Versus: players sign up with `/join`, a team is out after its second loss (winners' and losers' bracket). Seeding and the live bracket are on the Server tab.
- Private by default: only players on your list can join.

**Training in game**
- `/train` takes you through your lineups one by one; `/train jumps` and `/train boosts` do the same for movement.
- Practice commands: `/noclip`, `/god`, `/bot`, `/boost`, `/clear`, `/last` and more. `/menu` lists them all.

**Tools**
- Crosshair maker (reads and writes CS2 share codes), viewmodel editor (shows CS2's own weapons and hands once the server is set up) and key binds for every in-game command.

**Looks**
- The **Theme** menu has dark, light and your own colors. **System** takes the colors of your desktop and changes along with
  it: KDE, GNOME and other Linux desktops, and Windows' light or dark mode and accent color.

## Get started

The game server uses the CS2 you already have from Steam (about 1 GB extra, nothing to download), or a separate
75 GB copy if you prefer or CS2 is not on that PC. The playbook works without either.

### Windows

1. Download `cs2-mgr.exe` from the [Releases page](https://github.com/Life-Not-Found/cs2-mgr/releases) and run it.
2. CS2//MGR opens in its own window. (Windows 11 and an up-to-date Windows 10 have what it needs; otherwise it opens in
   your browser.)
3. On the **Server** tab, set up the server, pick a gamemode and press Start.

### Linux

Needs Rust 1.80 or newer:

    cargo run --release

then open <http://127.0.0.1:7878> in your browser. For its own window instead, install WebKitGTK 4.1 (Arch:
`webkit2gtk-4.1`, Debian and Ubuntu: `libwebkit2gtk-4.1-dev`) and run `cargo run --release --features window -- --open`.

Notes for each system are in [docs/platforms.md](docs/platforms.md).

### NixOS

Add it to your system flake:

```nix
{
  inputs.cs2-mgr.url = "github:Life-Not-Found/cs2-mgr";

  outputs = { nixpkgs, cs2-mgr, ... }: {
    nixosConfigurations.my-pc = nixpkgs.lib.nixosSystem {
      modules = [
        ./configuration.nix
        cs2-mgr.nixosModules.default
        {
          programs.cs2-manager.enable = true;
          programs.cs2-manager.openFirewall = true;   # only when friends join your server
        }
      ];
    };
  };
}
```

Or only for your user: `nix profile install github:Life-Not-Found/cs2-mgr`. To try it without installing:
`nix run github:Life-Not-Found/cs2-mgr`.

**CS2//MGR** is then in your application menu. It opens in its own window, and closing the window closes the
manager; a game server with players on it runs on until they leave. `cs2-manager` in a terminal starts it without a window.
SteamCMD and `steam-run` come with it. They are unfree, but you do not have to allow that in your own configuration.

### Playing with friends

Friends outside your home network need UDP port 27015 forwarded on your router and a free
[game server token](https://steamcommunity.com/dev/managegameservers) (App ID 730). Keep that token to yourself.

## What has been tested

- **Linux (NixOS)**: used regularly with a real server.
- **Windows**: GitHub builds and tests the exe on Windows. Setting up and running a real server was tried in a Windows 11 virtual machine with an earlier version. Reports are welcome.
- Arch and other distributions: not tested.

## New versions

When a new version is out, a "New version" link appears at the top of the page. Your data stays where it is.

- **Windows**: the manager asks whether to update. **Update now** downloads the new exe, checks it, replaces the old one and
  restarts the manager. The game server stops, so do it when nobody is playing. Nothing is
  installed without your click.
- **NixOS**: run `nix flake update cs2-mgr` and rebuild (or `nix profile upgrade cs2-mgr`), then stop and start the manager.
- **From source**: `git pull`, then `cargo run --release`.

## Settings

Defaults, then `config.toml`, then environment variables, then flags.

| Setting | Flag | Environment | Default |
|---|---|---|---|
| Address | `--bind` | `CS2M_BIND` | `127.0.0.1:7878` |
| Data folder | `--data-dir` | `CS2M_DATA_DIR` | your user data folder |
| Access token | `--token` | `CS2M_TOKEN` | none |
| Look for new versions | | `CS2M_UPDATE_CHECK` (`0` = off) | on |
| Config file | `--config` | | `<config folder>/cs2-manager/config.toml` |

How it shows up:

| Flag | |
|---|---|
| `--open` | opens the window, or shows the one that is open. On Windows that happens without a flag |
| `--browser` | opens the page in your browser |
| `--headless` | no window (a server without a screen, or autostart); on Linux that happens without a flag |
| `--stop` | closes the manager |

A build without the window (plain `cargo run`) opens the browser for `--open`. While the manager runs, <http://127.0.0.1:7878>
works in any browser too, window or not.

The manager only listens on your own PC. Any other address is refused unless you set an access token.

## Your data

Everything stays in the data folder on your PC. There is no account and no tracking. The manager goes online to download the
server and its plugins from their official sources, to check for updates of CS2 and of the manager itself (on GitHub), to look up Workshop maps, and to load map pictures and fonts.

## AI disclosure

This project is **AI MADE** (`AI:X`, "execute") on the [0rwx framework](https://0rwx.com/), a simple scale for how much AI
was used. The code, the tests and the documentation were written by an AI, Anthropic's Claude. A person decides what gets built
and tries it in the game, but does not review the code line by line. Keep that in mind before you run it, above all on a
server that is open to the internet.

## Development

See [docs/development.md](docs/development.md) and [docs/api.md](docs/api.md). In-game commands are described in
[plugin/CaptureThrows/README.md](plugin/CaptureThrows/README.md).

## Licence

[MIT](LICENSE). Work by others is listed in [THIRD-PARTY.md](THIRD-PARTY.md).

Not affiliated with or endorsed by Valve. Counter-Strike and Steam are trademarks of Valve Corporation.
