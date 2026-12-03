# VIctory Together on Linux

A Linux launcher with the multiplayer settings. The game layer itself is a Windows
program (it turns the game's Direct3D 12 into the PC's), so on Linux it runs under
**Proton** (GE-Proton recommended) or **Wine with vkd3d-proton**; the launcher sets that
up and passes your choices on. The dedicated server runs natively.

> **Untested on real Linux hardware so far.** The game layer was developed on Windows
> with an AMD RX 9070 XT; whether vkd3d-proton handles everything it uses is not known
> yet. The launcher, the installer and the server are tested; please report what you
> find.

## Install (one line)

```sh
curl -fsSL https://raw.githubusercontent.com/PigeonBoi69/VIctory-Together/main/linux/install.sh | bash
```

It installs into `~/.local/share/victory-together` (no root), adds `victory-together`
and `victory-mp-server` to `~/.local/bin`, and a **VIctory Together** menu entry. Only
the server, on a box without the game: `VT_SERVER_ONLY=1` before `bash`.

Needs Python 3 and, for the window, Tk (`python3-tk` on Debian/Ubuntu, `python3-tkinter`
on Fedora, `tk` on Arch). Without Tk, the terminal commands below work the same.

## With VIctory xmem (recommended on AMD)

If [VIctory xmem](https://github.com/lobomfz/VIctory-xmem) already runs on your PC, use
its build with the multiplayer addons,
[VIctory-Together-xmem](https://github.com/PigeonBoi69/VIctory-Together-xmem). This line
installs the launcher, switches your xmem folder to that build (your Mesa and
vkd3d-proton builds are kept) and rebuilds it:

```sh
curl -fsSL https://raw.githubusercontent.com/PigeonBoi69/VIctory-Together/main/linux/install.sh | VT_XMEM_DIR=~/VIctory-xmem bash
```

Then in the launcher the engine is **VIctory xmem**, and PLAY runs your folder's
`run.sh play` with the multiplayer settings. Back to xmem's own build:
`git -C ~/VIctory-xmem checkout main && ~/VIctory-xmem/build.sh`.

## The launcher

`victory-together` opens the window:

- **GAME**: the game folder (with `game_scarlett_master.exe`), the runner (each Proton
  under Steam's `compatibilitytools.d` and `steamapps/common`, and Wine), translate and
  warm before playing (needed the first time; it takes a while), and launch overrides
  (`VICTORY_*` settings, as in the Windows launcher).
- **MULTIPLAYER**: on or off, Join or Host, your name, the address and the UDP port, and
  **RUN DEDICATED SERVER** (its output goes to the LOG tab).
- **PLAY**: runs the game. The Windows launcher's own settings (`launcher.txt` inside the
  prefix) are kept, so the two behave the same.

From a terminal:

```sh
victory-together play --game ~/Games/YourGame --mp join --addr 192.168.1.20 --name Me
victory-together play                       # again, with what was kept
victory-together server --port 47770        # the dedicated server
victory-together settings                   # what is kept, the runners found, the command
```

The Wine prefix, logs and server data are in `~/.local/share/victory-together`; the
settings in `~/.config/victory-together/settings.json`.

## Steam Deck

Desktop mode, then the install line in Konsole. Add `victory-together` as a non-Steam game
to start it from Gaming mode (the launcher's window needs Tk, which SteamOS may not have;
`victory-together play` from a small script works without it).

## The server

`victory-mp-server --port 47770`, or Docker (`server/` in the repository). See
[server/README.md](../server/README.md).
