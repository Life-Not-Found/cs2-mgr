# Game server: Windows, Arch Linux, NixOS

The real server is only used regularly on NixOS. Windows and Arch follow Valve's notes and tests with a fake server, so treat
those parts as a first-run checklist.

## All platforms

- Game files, picked when you set the server up (Server page; later Server files, Change):
  - **Use the CS2 you play on** (when CS2 is installed through Steam on the same PC): on Linux the server folder gets a
    link for every `.vpk` of your CS2 (99% of the size) and its own copy of everything else, about 1 GB. On Windows
    every file is copied (about 70 GB, but nothing to download): CS2's Windows server reads no game data through a
    linked `.vpk`, wherever the link points. Your CS2's files are only read: nothing in its folder is written, renamed,
    deleted or hard-linked, so Steam's file check and VAC see it exactly as before. Each start brings over what Steam
    changed, so the server is always your CS2's version (on Windows a start with more than 1 GB to copy shows it as an
    Update from CS2 first); it cannot update on its own, so after a CS2 update open Steam once. Not possible with the
    Windows version of CS2 run through Proton on Linux (no Linux server program in it). Research and tests:
    docs/server-install-research.md.
  - **Download a separate copy**: about 70 GB through SteamCMD; keep 75 GB free. The page shows the free space.
- Switching an installed server between the two, or moving it, first shows what it deletes and moves, and starts only
  after Confirm. From a separate copy to your CS2's files: on Linux its `.vpk` files are deleted and links take their
  place (about 70 GB freed); on Windows the files of the same CS2 build stay as they are (only their times change), so
  nothing is copied twice, and the free space needed is only what the folder grows by.
- The server folder can be on any drive, also a different one from your CS2 (links work across drives); Browse picks one. With your
  CS2's files on Linux the drive must allow links: not FAT or exFAT. Server files, Change, with another folder moves an
  installed server there: a rename on the same drive, otherwise a copy (links stay links) and the old folder removed.
  The new folder must be new or empty.
- The manager runs SteamCMD from your PATH if it finds one, otherwise it downloads Valve's SteamCMD into its own data folder.
- By default the server is LAN only (`sv_lan 1`) with cheats on, for practice. Internet servers need a game server login token (GSLT).

### Friends over the internet

Server files and connection, **Who can join**:

- **Only my network (LAN)**: `sv_lan 1`.
- **Anyone with my address**: `sv_lan 0`, forward UDP 27015 on your router (and open it in the firewall, see NixOS).

Friends over the internet need a **GSLT** ([steamcommunity.com/dev/managegameservers](https://steamcommunity.com/dev/managegameservers),
App ID 730): without one CS2 logs on anonymously and says "Connections will be restricted to LAN only". Set a password
(preset, Server settings, `sv_password`) so only friends get in. A server with a token is listed in the community
browser; turn on Private (Playing with friends) to keep strangers out. Friends join from your Steam profile while
your CS2 is connected through the public address. A Steam relay option (no port forwarding) was tried and removed: CS2
clients could not connect by the relay address.
- **Connect in CS2** opens `steam://connect/<address>:<port>`, so CS2 must be installed through Steam on the PC you play on.
  The server is set up from it or as a separate copy (see Game files above).
- Settings (map, port, mode, token, server folder, extra arguments) are in the Server panel and saved in `server.json`.
- The **launch wrapper** setting puts a command in front of both SteamCMD and the server (for example `steam-run`).
  It and the SteamCMD path can only be changed from the machine itself unless `allow_exec_settings = true` is set in `config.toml`.

## Windows

- The window is drawn by Microsoft's WebView2 Runtime, which Windows 11 and an updated Windows 10 have. Without it the page opens
  in the browser, and a message box keeps the manager running until OK.
- Closing the window stops the game server too: on Windows the server belongs to the manager. The window asks first.
- Install the Steam client. The dedicated server loads `steamclient64.dll` from it (Valve's CS2 server notes). The panel warns if it is missing.
- Nothing else to install: the manager downloads `steamcmd.exe` itself.
- Server binary: `game\bin\win64\cs2.exe`.
- Allow `cs2.exe` through Windows Firewall (private networks) on the first prompt if other PCs will join.
- Console commands go to the server over RCON on 127.0.0.1 (the server gets `-usercon` and a new random
  `rcon_password` at every start, never written to the log); its output comes back through pipes. If Windows Firewall
  asks about `cs2.exe`, allow private networks for others to join; RCON from this PC needs nothing.
- Stopping sends `quit`, then ends the process tree with `taskkill`.

## The window on Linux

- WebKitGTK 4.1 draws it (cargo feature `window`; the NixOS package has it). Lineup videos in it need GStreamer's plugins
  (good, bad, libav). Tested on X11 and Wayland with AMD graphics.
- NVIDIA: the driver and WebKitGTK can disagree on Wayland (a blank window, or it closes at once). The manager sets
  `__NV_DISABLE_EXPLICIT_SYNC=1` for itself when it finds the driver; untested. If the window stays blank, try
  `WEBKIT_DISABLE_DMABUF_RENDERER=1 cs2-manager --open` (slow on a large screen), or use `cs2-manager --browser`.
- The desktop takes the window's icon from `cs2-manager.desktop`. A package installs it; otherwise the window writes a hidden one to
  `~/.local/share/applications` at each start, and takes it away once a package has brought its own.
- Its size and what the page remembers (key binds, folded cards) are in `window.json` and `window/` in the data folder.

## Arch Linux

- Enable the `multilib` repository in `/etc/pacman.conf`.
- Easiest: install `steamcmd` from the AUR (`yay -S steamcmd`). It pulls in the 32-bit libraries and lands on PATH, so the manager finds it.
- Or let the manager download SteamCMD; then you need `lib32-gcc-libs` (the install fails with a "cannot open shared object file" hint if not).
- Before starting, the manager links SteamCMD's `steamclient.so` to `~/.steam/sdk64/` if that is missing (Valve says the server looks there).
- Server entry point: `game/cs2.sh`.

## NixOS

`game/cs2.sh` starts with `#!/bin/bash`, and NixOS has no `/bin/bash`, so starting it directly fails with
"No such file or directory" even though the file is there. `steam-run` provides a normal Linux file layout to run it in.

- **Automatic:** on NixOS the manager runs the server (and any SteamCMD it downloaded itself) through `steam-run`
  whenever `steam-run` is on PATH. Nix-built programs such as the nixpkgs `steamcmd` are run directly.
  The log says so ("NixOS: starting the server through steam-run"). A **Launch wrapper** you set always wins.
- The flake has a NixOS module (`programs.cs2-manager.enable`) and a package with a menu entry; see the README.
- `nix develop` in the repo puts `steam-run` and `steamcmd` on PATH, and so does `nix run` (the package wraps the binary).
- Without the repo flake, add them to your system:

```nix
{ lib, pkgs, ... }: {
  nixpkgs.config.allowUnfreePredicate = pkg:
    builtins.elem (lib.getName pkg) [ "steamcmd" "steam-run" "steam-unwrapped" "steam-original" ];
  environment.systemPackages = [ pkgs.steamcmd pkgs.steam-run ];
  networking.firewall.allowedUDPPorts = [ 27015 ];   # only needed for other PCs; connecting from the same PC works without it
  networking.firewall.allowedTCPPorts = [ 27015 ];
}
```

If the server starts but the panel stays on "Starting… waiting for port", click **Copy log** and send it: the server is
running but not opening its game port, and the log says why. A NixOS forum thread reports the CS2 server missing
libraries even under `steam-run`; if that is what the log shows, `programs.nix-ld.enable = true` is the next thing to try.

## First run checklist

1. Open the manager, Server page: pick where the game files come from and whether to add the in-game plugin, then
   **Set up the server**. The steps show with their progress; the console below has the details.
2. A separate copy: a failed first SteamCMD run is retried once, because SteamCMD updates itself on first use.
3. **Start**. The status goes from "Starting… waiting for port" to "Running, ready on port 27015" once the server
   opens its port (this can take a while on first start). Then **Connect in CS2**.
4. If something fails, click **Copy log** and add it to your bug report. It includes platform, distro, SteamCMD path,
   wrapper, the last exit and the last 200 log lines. Each run is also saved under `<data dir>/logs/`.
