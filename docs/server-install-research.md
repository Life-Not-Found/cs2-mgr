# Server install from the CS2 client's files: research

Research only, 2026-12-22. No manager code was changed. Each claim is labelled:

- **[tested]**: run on the test PC (NixOS, ext4) with dummy data or a throwaway folder. The commands are in `tests/research/`.
- **[documented]**: a source is linked.
- **[assumed]**: neither tested nor sourced.

Some sources could not be read directly. The Valve Developer Wiki sits behind a bot check, and the Steam Support FAQ loads
its text with JavaScript. For those pages the quotes come from search-engine copies, and they are marked *(via search)*.

Hard rules followed: nothing in the real client install was written, relinked or deleted. The client was only listed,
`stat`ed and hashed. The client was never launched. Every write test used dummy apps or a folder made of hardlinks to
the **manager's own** server install. The largest download was 646 MB.

## The original question

> "The CS2 game files are the same as the server files. Is it safe to run the server from those files while playing
> CS2? If so, is it still safe if the server uses plugins?"

| Part | Answer |
| --- | --- |
| The files are the same | **Yes** [tested]. On the test PC every file the server needs (70.96 GB) is in the client with the same name and size. All 645 MB of non-VPK files have identical SHA-1s. Both installs have the same three depots at the same manifest IDs (2347770, 2347773, 2347774; build 27459479). The client only adds two 8-byte depots (734, 735) and its own caches. |
| Run the server from the client folder, no plugins, while playing | **Unknown, probably harmless, not recommended.** No Valve source covers it either way. It also writes logs, Workshop downloads and `cfg` files into the client's folder. On Windows it can block Steam updates of CS2 while it runs. |
| The same with plugins | **No.** Metamod is loaded through the client's own `gameinfo.gi` and `addons/` folder. The client would very likely load it too, and Valve said in 2023 that "any tampering with CS code will result in a VAC ban". |

## Part 1: the eight claims

**1. With no plugins, running `cs2 -dedicated` from the client install while playing is safe. Unproven.**
- [documented] Valve says the client and server were merged into app 730, and that "the `-dedicated` parameter allows
  Counter-Strike 2 to launch as a dedicated server" from `cs2.exe`
  ([Valve wiki](https://developer.valvesoftware.com/wiki/Counter-Strike_2/Dedicated_Servers) and its
  [Chinese](https://developer.valvesoftware.com/wiki/Zh/Counter-Strike_2/Dedicated_Servers) version, via search). The
  page does not say whether running it from a client install while the client runs is allowed.
- [tested] A running server writes inside its install folder. It keeps `game/bin/linuxsteamrt64/counterstrikesharp.log`
  and the CounterStrikeSharp logs open for writing (read from `/proc/<pid>/fdinfo` of the real server on the test PC), and it
  puts Workshop maps under `game/bin/linuxsteamrt64/steamapps/workshop`. From the client folder, all of that would land
  in the client's install.
- [tested, Wine only] On Windows, a file one program has open cannot be renamed or replaced by another. Steam updates
  by renaming, so an update of CS2 would likely fail while the server runs from those same files. See Part 2.6.
- No Valve source says this gets anyone banned, and none says it is fine.

**2. With plugins, sharing the install is unsafe because Metamod needs a line in game/csgo/gameinfo.gi, which the client
also reads. Confirmed.**
- [documented] AlliedMods: "In CS2 this is `csgo/gameinfo.gi`", add `Game csgo/addons/metamod`, and "Make sure the
  Metamod entry is the **first** in the searchpaths list"
  ([AlliedMods wiki](https://wiki.alliedmods.net/Installing_SourceMM)). CounterStrikeSharp gives the same steps
  ([docs](https://docs.cssharp.dev/docs/guides/getting-started.html), via search).
- [tested] The client's own `game/csgo/gameinfo.gi` sits at the same path, with the same `SearchPaths` block and the
  same `Game_LowViolence` line the guides insert under.

**3. A client with that edit could load Metamod itself. Very likely true; unproven without running a modified client,
which this research does not do.**
- [tested] How Metamod hooks in: it ships `addons/metamod/bin/linuxsteamrt64/libserver.so`. The `Game
  csgo/addons/metamod` search path, placed first, makes the engine load that file instead of the game's
  `csgo/bin/linuxsteamrt64/libserver.so`. The client install contains that same `libserver.so`.
- [assumed] The client loads `libserver.so` whenever it hosts a game locally (Practice, offline with bots). With a
  shared install it would load Metamod's copy, which then loads CounterStrikeSharp and the .NET runtime into the client
  process.

**4. That client may be refused from matchmaking or VAC-secured servers, and no Valve statement says it causes a ban.
Wrong. The risk is a ban, not just being refused.**
- [documented] In October 2023 Valve warned that AMD's Anti-Lag+ was "implemented by detouring engine dll functions" and
  that "any tampering with CS code will result in a VAC ban". Accounts were banned, and later unbanned because AMD's
  driver was at fault
  ([PC Gamer](https://www.pcgamer.com/valve-warns-counter-strike-2-players-use-amds-anti-lag-feature-get-banned/),
  [Tom's Hardware](https://www.tomshardware.com/news/counter-strike-2-check-amd-drivers-anti-lag-plus-prevent-bans);
  secondary sources quoting Valve's post). Metamod's SourceHook works the same way: it hooks engine functions.
- [documented] Steam's VAC FAQ, via search: "modifications to a game's core executable files and dynamic link libraries"
  can trigger a VAC ban ([Steam Support](https://help.steampowered.com/faqs/view/571A-97DA-70E9-FF74)).

**5. `-insecure` on the server affects only the server process and does not protect the client. Confirmed.**
- [documented] Steam's FAQ, via search: "individual instances of a game can choose at run-time whether they are secure
  or insecure" ([Steam Support](https://help.steampowered.com/faqs/view/571A-97DA-70E9-FF74)). It is a per-process
  setting.
- [tested] The manager does not pass `-insecure` at all (`servers.rs` launch arguments). Its server is VAC-secured
  unless the user adds the flag.

**6. A separate server folder with its own gameinfo.gi and addons/ makes it safe to play on the same PC. Confirmed for
files; no Valve statement about the running processes.**
- [tested] The client reads its own install folder. The manager's server folder is a different path, and on the test PC a
  different drive. With the server running, all of its open game files are inside its own folder.
- [assumed] VAC does not treat another program's process (a dedicated server, even with Metamod) as tampering with the
  client. Hosting a LAN server on the gaming PC is common practice, but no Valve page says it is allowed.

**7. Hardlinking only the VPKs keeps that separation, and VAC does not object to the client's VPKs having a second
hardlink. The separation part is confirmed; the VAC part is unproven and cannot be tested safely.**
- [tested] A hardlinked VPK is the same file, so the client reads exactly the same bytes as before. The CS2 server opens
  all its VPKs read-only (88 of 88, from `/proc/<pid>/fdinfo` on the test PC). SteamCMD never writes into an existing file; see
  Part 2. Linking VPKs only, and never `gameinfo.gi`, `cfg/`, binaries or `addons/`, keeps everything Metamod and the
  plugins touch out of the client.
- [assumed] VAC does not look at link counts. No source mentions it either way. The only visible difference is the
  `st_nlink` / `NumberOfLinks` field, plus a changed ctime on the client's VPKs when the links are made. Proving this
  would take a real account, so it stays unproven.

**8. CS2 updates overwrite gameinfo.gi, removing the Metamod line. Partly right.**
- [documented] AlliedMods: "redo these changes every time a developer pushes a change that modifies gameinfo.gi"
  ([wiki](https://wiki.alliedmods.net/Installing_SourceMM)). Only updates that change the file overwrite it, not every
  update.
- [tested] SteamCMD also replaces any file that differs from the manifest whenever it verifies: on `validate`, and on any
  `app_update` that has no appmanifest (Part 2.1, steps 7 and 8). The manager already re-checks the line on every start
  (`addons::sync_gameinfo`).

**Also asked**
- **Joining your own plugin server from your client.** No VAC risk found. [documented, third party] Modded servers "do
  not ... award VAC bans to players that connect"
  ([supercraft](https://wiki.supercraft.host/wiki/counter-strike-2/sourcemod_metamod/), not Valve). [assumed] Plugins run
  in the server process only. Nothing is installed into the client.
- **Plugins that put the account or the GSLT at risk.** [documented] Valve bans the GSLT of servers that "generate or
  simulate items that are not owned by a player" (custom knives, skins, gloves), fake inventories or ranks. The ban is
  "non-negotiable" and also affects players' trading
  ([Steam Support](https://help.steampowered.com/faqs/view/07AF-502E-A104-BD4B), via search). The manager's plugins
  do none of this. The weapon-skins idea was already declined for this reason (CLAUDE.md).
- **GSLT for LAN only.** [documented, via search] A GSLT is needed to be listed and reached over the internet
  ([Valve wiki](https://developer.valvesoftware.com/wiki/Counter-Strike_2/Dedicated_Servers)). [tested, earlier] The
  manager sends `sv_setsteamaccount` only when a token is set, and passes `+sv_lan`.
- **Ports.** The server uses 27015 (UDP and TCP) by default. [tested, earlier session] Steam itself holds 27036 on the test PC.
  [assumed] The client's own port 27005 does not clash with the server's 27015.
- **Shared cfg files and logs.** Only a problem when the folder is shared (claim 1). With separate folders, or VPK
  links only, each side has its own `cfg/`, `logs` and `addons/`.
- **Steam updating while the server runs.** See Part 2.6.

**Verdict:** none of these findings makes a VPK-only hardlink unsafe for the client's files. One open point remains: the
VAC side of a shared inode (claim 7) cannot be proven, and the cautious options are D and E.

## Part 2: hardlinks and SteamCMD

### 2.1 Does `app_update 730` accept hardlinked VPKs and fetch only the rest?

**Yes.** [tested] `tests/research/steamcmd_730_vpk_links.sh`: a new folder held only hardlinks to the 728 VPKs (70.5 GB)
of the manager's own server install. There was no appmanifest and no other file. A plain `app_update 730` (no
`validate`) finished in 95 s:

- all 728 VPKs kept their inodes (still linked)
- 646.5 MB of new data in 2403 files (`libclient.so`, `libserver.so`, panorama videos, ...)
- result: "Success! App '730' fully installed"

The progress line counted the existing files as downloaded ("70990601090 / 71146539492"), but only 646 MB reached the
disk. A watchdog was set to kill SteamCMD at 2 GB of new data and never fired.

With no appmanifest, SteamCMD checks every existing file and keeps the ones that match. [tested]
`tests/research/steamcmd_links.sh`, app 1007:

- **Step 5 (no appmanifest, all files correct):** nothing replaced. The strace shows each file renamed into
  `steamapps/downloading/<app>/` and back, so inodes and links are kept.
- **Step 8 (no appmanifest, one stale file, no `validate`):** that one file replaced, by rename.
- **Steps 1 and 2 (`app_update` and `app_update validate`, everything intact):** nothing touched.

### 2.2 Does SteamCMD write in place, or write a new file and rename it?

**It writes a new file and renames it, in every case tested. Nothing was ever written through a link.**

[tested] `tests/research/steamcmd_links.sh` uses app 1007 (Steamworks SDK Redist, anonymous, ~40 MB). "a" is the SteamCMD
install and "b" stands in for the client, with every file hardlinked. strace logged `openat`/`rename*`/`unlink*`.

| Case | a | b ("client") |
| --- | --- | --- |
| update with nothing to do; `validate` with everything intact | untouched | untouched, still linked |
| repair: 4 bytes changed in place, then `validate` | new inode, correct content | untouched |
| one file missing, then `validate` | file downloaded | untouched |
| stale file (older content), `validate` | new inode | untouched (keeps the stale content, link broken) |
| stale file, no appmanifest, no `validate` | new inode | untouched |

strace, across all runs: SteamCMD opened **no existing file under the install for writing**. Every write was `O_CREAT`
into `steamapps/downloading/<app>/` or a `.temp_write_*` file. A repair goes like this:

1. `rename(a/steamclient.so, a/steamapps/temp/1007/steamclient.so)`: the old file is moved aside. Its unchanged chunks are
   copied from there (`state_1007_1006.patch`).
2. The new file is built in `a/steamapps/downloading/1007/`.
3. `rename(a/steamapps/downloading/1007/steamclient.so, a/steamclient.so)`.

**Interrupted repairs** [tested] `tests/research/steamcmd_interrupt.sh`: SteamCMD was killed with SIGKILL at 14 moments
between 3 s and 10 s. The "client" file was unchanged every time. A later run finished cleanly.

**Windows** [tested under Wine only] `tests/research/steamcmd_wine.sh` ran Valve's `steamcmd.exe` on app 1007. Same
pattern: no write opens of the existing file, the old file moved to `steamapps\temp\1007`, the new one moved in from
`steamapps\downloading\1007`, and the "client" file unchanged. Wine maps these to Linux syscalls, so this shows
SteamCMD's Windows code path, not NTFS. Procmon on real Windows was not run.

**Not tested:**
- A real build-to-build update. Getting an old manifest needs SteamDB's history. The repair above uses the same patch
  step (`*.patch` state, chunks copied from the moved-aside old file), and the stale-file rows look the same on disk.
- The Steam desktop client. [assumed] It uses the same content system: the client library on the test PC has the same
  `steamapps/downloading` and `steamapps/temp` folders. [documented, forum] Its errors read "Failed to move staging
  folder" ([Steam forum](https://steamcommunity.com/discussions/forum/1/541907867771635360)).

**DepotDownloader can write in place.** [documented, source]
[ContentDownloader.cs@d4a47ed](https://github.com/SteamRE/DepotDownloader/blob/d4a47ed109ac9ecbaac6d225492254761f67bb76/DepotDownloader/ContentDownloader.cs#L1100-L1160):

- With an old manifest entry for a file, it moves the file to `.DepotDownloader/staging` and writes a new one.
- With no old manifest ("No old manifest or file not in old manifest. We must validate."), it runs
  `File.Open(fileFinalPath, FileMode.Open)`, `SetLength`, and writes the downloaded chunks into the existing file
  (line 1333).

[tested] `tests/research/depotdownloader_links.sh`, step 2: a fresh folder with one file hardlinked to a stale copy. The
**"client" file was changed, written through the link**. Step 3, with its own state and `-validate`: new inode, client
untouched.

### 2.3 Which files are safe to link? The size split

[tested] Read-only listing of the client install on the test PC:

| | Client | Manager's server install |
| --- | --- | --- |
| all files | 4439 files, 78.24 GB | 3748 files, 72.90 GB (incl. Workshop maps, addons) |
| `.vpk` | 728 files, 70.50 GB | 751 (23 of them Workshop) |
| everything else | 7.74 GB | 0.84 GB |
| server game files also in the client, same size | | 3104 files, 70.96 GB (VPK 70.31, other 0.646) |

- The client's extra 7 GB is old CS:GO leftovers (`csgo/`), replays, icon and font caches.
- Different between the two: only `game/csgo/gameinfo.gi` (Metamod line) and `game/csgo/cfg/server.cfg`. The server's
  own additions are `cfg/cs2m/`, gamemode cfgs, SharpTimer, addons, Workshop maps and logs.
- Safe to link: `*.vpk` outside `addons/` and the Workshop folder. CS2 opens them read-only [tested] and SteamCMD replaces
  them by rename [tested]. Everything else (0.65 GB) must be a separate copy: binaries, `gameinfo.gi`, `steam.inf`,
  `cfg/` and the rest. The manager itself writes several of these in place (`std::fs::write` on SharpTimer configs and
  cfgs in `addons.rs`).
- **The server needs nothing the client lacks**, as long as the client is a native Linux install. The server's three
  depots are a subset of the client's.
  - [assumed] On Windows the client and server likewise share the Windows binaries depot (2347771).
  - [assumed] A Linux PC that runs CS2 through Proton has the Windows binaries instead. Approach A then downloads the
    Linux depot 2347773 (1.95 GB) by itself, and C cannot work.

### 2.4 Fetching only non-VPK files or single depots

- **DepotDownloader 3.4.0** (nixpkgs `depotdownloader`). [tested] Anonymous login works for app 730.
  - `-app 730 -depot 2347770 -filelist list.txt` with only `game/csgo/gameinfo.gi` fetched that file alone (9.6 KB).
  - `-manifest-only` writes every file with its SHA-1, useful for comparing installs.
  - [documented] `regex:` lines in the file list ([README](https://github.com/SteamRE/DepotDownloader)).
  - Risk: the in-place writes in 2.2. One file-list mistake that matches a linked VPK writes into the client. It also
    adds a .NET dependency.
- **SteamCMD.** [assumed, not found in any docs] There is no per-file filter. `download_depot` fetches whole depots. Not
  needed anyway: 2.1 shows `app_update` already downloads only what is missing.

### 2.5 Client and server on different versions

- [tested, 2026-12-17, CLAUDE.md] A server on 1.42.0.1 with a 1.42.0.2 client: the client is told it is out of date, and
  the server logs `Bad host version 14202` / `NETWORK_DISCONNECT_REJECT_OLDPROTOCOL`. Nobody can join until both match.
- With links, either side's update breaks the links of the files it changes, because each new file is a new inode.
  Nothing breaks, but disk use grows by the changed VPKs until they are relinked.
- Detection, all cheap:
  - `steam.inf` `PatchVersion` on both sides (both 1.42.0.2 today)
  - the depot manifest IDs in both `appmanifest_730.acf` files
  - the UpToDateCheck the manager already does before each start
- Equal manifest IDs plus `StateFlags 4` mean identical content, so relinking needs no hashing of unchanged files.

### 2.6 Filesystem limits

| | Hardlink | Reflink (copy-on-write) |
| --- | --- | --- |
| ext4 | yes, within one filesystem [tested] | no: "Operation not supported" [tested] |
| btrfs | not across subvolumes: EXDEV [documented: [kernel commit](https://android-kvm.googlesource.com/linux/+/3ab3564f018b9b265d0258e4a231794bacd5ad85)] | yes across subvolumes of one mount; across separate mounts only since a 2022 patch ([lore](https://lore.kernel.org/all/20220218131910.GT12643@twin.jikos.cz/t/); merged in 5.18 [assumed]) |
| XFS | yes [assumed] | yes when made with `reflink=1`, the default in recent xfsprogs [assumed] |
| NTFS | same volume only, files only ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/fileio/hard-links-and-junctions)); max 1023 links a file [assumed] | no |
| ReFS / Dev Drive | yes [assumed] | block cloning "beginning in Windows 11 24H2" ([Microsoft](https://learn.microsoft.com/en-us/windows/dev-drive/)) |
| exFAT, FAT32 | no [assumed] | no |
| across drives | no: "Invalid cross-device link" [tested, ext4 to tmpfs] | no |

- **Files in use on Windows** [tested under Wine, `tests/research/win/share.c`]. One name of a hardlinked file was held
  open and Steam's two steps were tried on the other name:

  | Share mode the server opens it with | Move aside (step 1) | Replace (step 3) |
  | --- | --- | --- |
  | `FILE_SHARE_READ` | sharing violation (32) | access denied (5) |
  | `FILE_SHARE_READ\|WRITE` | sharing violation (32) | access denied (5) |
  | `FILE_SHARE_READ\|WRITE\|DELETE` | ok | access denied (5) |

  [assumed] Real NTFS behaves the same, and CS2 opens VPKs without `FILE_SHARE_DELETE`. If so, on Windows **Steam cannot
  update CS2's linked VPKs while the server runs**, and the manager's SteamCMD cannot update the server while CS2 runs.
  The update fails; it does not corrupt anything.
- **On the test PC** [tested] the client is on `/mnt/games` (ext4, nvme0n1p1) and the manager's data on `/` (ext4, nvme1n1p2).
  Linking needs the server folder on `/mnt/games`. Reflinks are not available on either drive.

## Comparison

Disk and download figures are for the test PC's build (server 70.96 GB, of which VPKs 70.31 GB).

| | Risk to the client | Extra disk | Download | Updates | OS support |
| --- | --- | --- | --- | --- | --- |
| **A.** Link VPKs, then SteamCMD `app_update` in that folder | Low. SteamCMD never wrote through a link (Linux tested, Windows under Wine). Shared inode: VAC unproven (claim 7). | ~0.65 GB, plus changed VPKs until relinked | 0.65 GB first time [tested]; each update downloaded again for the server | Server updates itself. Links of changed files break; relink when both sides match. | Linux: same filesystem, not across btrfs subvolumes. Windows: same NTFS volume; updates blocked while the other side runs. |
| **B.** Link VPKs, then DepotDownloader for non-VPK only | Medium. DepotDownloader writes in place without state [tested]; one filter mistake reaches the client. | ~0.65 GB | 0.65 GB | VPK changes must come from the client or by relinking; DepotDownloader must never touch VPKs. | Same as A, plus .NET. |
| **C.** Link VPKs, copy the rest from the client | Lowest write surface: the manager only reads the client. VAC same as A. | ~0.65 GB | none | Server follows the client: it can only update once Steam has updated CS2. | Same as A. Not with a Proton client on Linux. |
| **D.** Reflink copy | None: separate files, no shared inode, so claim 7 does not apply. | grows only by what updates change | none | Fully independent; SteamCMD's renames are fine. | btrfs, XFS (reflink=1), ZFS with block cloning; Windows Dev Drive / ReFS on 11 24H2+. **Not ext4 or NTFS, so not on the test PC.** |
| **E.** Full separate install (today) | None | 71 GB | ~71 GB (compressed less) | Independent | Everywhere |

A is not rejected. In every test SteamCMD wrote new files and renamed them, including repair, stale, missing,
no-manifest and interrupted runs, on Linux and Windows-under-Wine. A real build-to-build update and real NTFS remain
untested, so the recommendation adds a check after each update rather than trusting it blindly.

## Recommendation

**Default stays E. Use D automatically where the filesystem supports it. Offer A+C as an opt-in setting, off by default,
with the warning that the VAC side of shared files is unproven.** This follows the rule "recommend the cautious option
when it can't be proven". On the test PC it means E unless the user opts in and moves the server to `/mnt/games`.

1. **Finding the client.**
   - Read `libraryfolders.vdf` and take the library whose `apps` lists `730`:
     - Linux: `~/.local/share/Steam/steamapps/`, `~/.steam/steam/steamapps/`, or Flatpak
       `~/.var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/`
     - Windows: `SteamPath` from `HKCU\Software\Valve\Steam`, then `steamapps\libraryfolders.vdf`
     - `cs2cfg.rs` already finds the Steam root.
   - Then read `appmanifest_730.acf` and require:
     - `StateFlags` 4 (fully installed, no update pending)
     - the server's depots (2347770, 2347773 or 2347771, 2347774) present
     - the same manifest IDs as Steam's latest (UpToDateCheck)
   - Otherwise fall back to E.
2. **Same filesystem check and automatic fallback.**
   - Same `st_dev` (Linux; this also catches btrfs subvolumes) or the same volume serial (Windows).
   - Then try one real link and fall back to E on any error (EXDEV, EPERM, unsupported).
   - For D, try `FICLONE` / `cp --reflink=always` (Linux) or `FSCTL_DUPLICATE_EXTENTS_TO_FILE` (Windows) on one file.
   - The UI offers to put the server folder on the client's drive when they differ (on the test PC: `/mnt/games`).
3. **First install.**
   - Link every `*.vpk` (not under `addons/` or `workshop/`) into the server folder.
   - Run `app_update 730` with no appmanifest. Per 2.1 it checks everything and fetches only the rest (0.65 GB on
     the test PC). This is simpler and better tested than C's copy, and works for Proton clients.
   - C is the offline variant: copy the non-VPK files from the client instead of downloading them.
4. **Update.**
   - Before: record size and mtime of every shared VPK.
   - Run `app_update 730`; changed files arrive by rename.
   - After: if any shared file's mtime or size changed, something wrote through a link. Stop, warn, and tell the user to
     verify CS2 in Steam.
   - Then relink: when both appmanifests have the same manifest IDs, replace each server VPK that has one link with a
     link to the client's copy of equal size. Make the link under a temporary name in the server folder, then rename it
     over the old one. Nothing in the client is touched.
5. **Repair.** `app_update 730 validate`. It replaces bad files by rename and leaves the client alone [tested], then
   relink as in step 4.
6. **Uninstall.** Delete the server folder. This only removes the server's names for the shared files.
   - [tested implicitly: the test folders were deleted and recreated between steps with the other side unchanged]
   - Rust's `remove_dir_all` does not follow symlinks [assumed: documented since Rust 1.58.1].
7. **Metamod line in the server's gameinfo.gi only.**
   - `sync_gameinfo` already writes a temp file and renames it [tested: read the code]. Even a mistakenly linked file
     would be replaced, not written through.
   - Add a check that refuses to write when `gameinfo.gi` has more than one link.
8. **Protected-file check.**
   - Before every start and after every install or update, any server file with more than one link that is not a
     `.vpk`, or that lies under `gameinfo.gi`, `cfg/`, `bin/` or `addons/`, stops the start.
   - `tests/research/check_links.sh` is that check as a script (read-only; tested on dummy data: it passes a linked VPK
     and catches a linked `gameinfo.gi` and cfg).
9. **While CS2 or the server runs.**
   - Linux: either side can update while the other runs. A running process keeps the old file until it restarts.
     Afterwards versions may differ; show the mismatch (2.5) and relink when both match.
   - Windows: updates of shared VPKs fail while the other side has them open (2.6, Wine). The manager does not update
     the server while CS2 runs and says so. While the server runs, Steam may show an update error for CS2 until the
     server stops; the UI should say that.

## Follow-up: symlinks instead of hardlinks (built)

Other CS2 server projects share game files between servers with symlinks or overlays, never with a player's client:
- [dasisdormax/cs2-multiserver](https://github.com/dasisdormax/cs2-multiserver) symlinks each base file into every
  instance.
- [TooonyChen/cs2-multi-modded-server](https://github.com/TooonyChen/cs2-multi-modded-server) links its immutable files
  and copies the `cs2` program.
- [FemboyKZ/cs2docker](https://github.com/FemboyKZ/cs2docker) uses `cp -rs`. Its note: "The binary can't be symlinked
  because it checks it's own location".
- [Mecsek/cs2-bot-lab](https://github.com/Mecsek/cs2-bot-lab) and
  [Auto-Tournament/cs2-server-manager#68](https://github.com/Auto-Tournament/cs2-server-manager/pull/68) use overlay
  filesystems.

A symlink lives only in the server's folder. The client's file keeps its inode, link count and ctime, which removes the
one point claim 7 could not settle.

**[tested] `tests/research/steamcmd_symlinks.sh` (app 1007).** "a" is SteamCMD's folder, every file a symlink into "c",
the client stand-in. SteamCMD never opened a file in "c" for writing. Steps:

- `app_update` with nothing to do: links kept.
- `validate` with everything intact: links kept.
- no appmanifest: links kept.
- stale client file, then `validate`: that link became a real file; the client was unchanged.
- missing link, then `validate`: a real file downloaded.
- killed at four moments mid-repair: the client was unchanged each time.

**[tested] `tests/research/symlink_server.sh <server install>`.** Every `.vpk` symlinked into the manager's own install
(not the client), everything else copied: 728 links, 2983 copies, 813 MB.

- The real CS2 server ran from it: Metamod, CounterStrikeSharp, CaptureThrows and SharpTimer loaded, and de_dust2
  loaded.
- SteamCMD `app_update 730` with no appmanifest finished and kept all 728 links.
- The source install was untouched: no path, inode, size, mtime or ctime changed.
- steam-run can read `/mnt/games`, where the test PC's client lives.

**[tested] The built feature on the test PC, against the real client.**

- "Use the CS2 you play on" linked 728 files and copied 2462 (652 MB), then added the plugin.
- The real server ran: de_dust2, logged on to Steam, GC session.
- Afterwards, all 4781 entries of the client install had the same path, inode, link count, size, mtime and ctime as
  before.
- `tests/server/gamefiles_flow.py` covers the rest with a fake client: a CS2 update followed at the next start, Steam
  mid-update refused, switching to a separate copy and back.
- **Untested:** real Steam updating CS2 while the server runs.

**[tested] Windows: links do not work (fresh Windows 11 VM, CS2 1.42.0.2, 2026-12-22).** `cs2.exe -dedicated` run by
hand in the server folder:

| Layout | Result |
|---|---|
| every .vpk a symlink to the client (what the manager made) | `maps/de_dust2/world.vwrld ... requested but is not in the system`, CREATE_SERVER_FAILED |
| `maps/de_dust2.vpk` a real copy, the rest links | de_dust2 loads; prefab worlds in the linked pak01 chunks fail the same way |
| `maps/de_dust2.vpk` a symlink to a copy inside the server folder | fails like the first |
| directory junction to the client's `game/csgo` as an extra `Game` search path | `core/pak01_dir.vpk` and `csgo/pak01_dir.vpk` are opened at fixed paths before gameinfo.gi; with a real `pak01_dir.vpk` in csgo the junction's pak01 fails to mount ("unexpected") |

Only the index (`pak01_dir.vpk`, which carries small files inline) is read through a link. Windows reports a file
symlink's size as 0 (PowerShell `Length`), the likeliest reason; not proven. Hardlinks would work but change the
client's link count (ruled out above). So on Windows the manager copies every file from the client.

## Test scripts (`tests/research/`)

All use dummy data or throwaway folders under `~/.cache/cs2m-research`, never the client.

- `steamcmd_links.sh`: SteamCMD and hardlinks, steps 1 to 8, with strace (app 1007)
- `steamcmd_interrupt.sh`: SteamCMD killed mid-repair, client file checked (app 1007)
- `steamcmd_wine.sh`: Windows `steamcmd.exe` under Wine, same check (app 1007)
- `steamcmd_730_vpk_links.sh <server install>`: approach A on app 730, using links to a **server** install, with a
  2 GB watchdog
- `depotdownloader_links.sh`: DepotDownloader in-place writes (app 1007), anonymous app 730 file list
- `fs_links.sh <dir1> <dir2>`: hardlink and reflink support between two folders
- `win/share.c`: Windows sharing rules for a hardlinked file that is open
- `check_links.sh <client> <server>`: the read-only protected-file audit
- `steamcmd_symlinks.sh`: SteamCMD and symlinks into a client stand-in (app 1007), with strace and kills
- `symlink_server.sh <server install>`: the symlink layout on the real game, server run and SteamCMD, source checked

## Open questions

1. Accept a shared inode (opt-in A+C) without proof that VAC ignores link counts, or stay with E/D only?
2. On the test PC linking needs the server on `/mnt/games`. Move it there if the opt-in is taken?
3. On Windows, is "Steam cannot update CS2 while the linked server runs" acceptable, or should Windows get D/E only?
4. Worth confirming on a real Windows PC with Procmon (SteamCMD on app 1007, plus `share.exe` on NTFS)? Both use dummy
   data only.
