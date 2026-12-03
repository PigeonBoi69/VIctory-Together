#!/usr/bin/env python3
"""VIctory Together: the Linux launcher, with the multiplayer settings.

It runs the Windows build (victory.exe) under Proton or Wine with what you
choose here, and the dedicated multiplayer server natively. Python 3 and its
standard library only (Tk for the window); with no display, or with a
command, it works from the terminal:

    victory-together                 the window
    victory-together play [options]  play with the kept settings (options change and keep them)
    victory-together server          run the dedicated server here (Ctrl-C stops it)
    victory-together settings        show the kept settings and the runners found
    victory-together saves where | backup FILE [NOTE] | info FILE | load FILE
                                     game save packs (the same .zip as the Windows launcher's)
    victory-together get-proton      download the newest GE-Proton (x86_64) for Steam
    victory-together update          the newest release (and, with xmem, its build)
    victory-together --help

play's options: --shared-save on|off, --game DIR, --engine xmem|revictory, --xmem DIR (your VIctory xmem
folder with the multiplayer addons; sets --engine xmem), --runner proton|wine|PATH, --mp off|join|host,
--name NAME, --addr ADDRESS, --port PORT, --prepare / --no-prepare,
--extra "VICTORY_X=1; VICTORY_Y=2".

The settings are kept in ~/.config/victory-together/settings.json, and the
Wine prefix, the server and the logs in ~/.local/share/victory-together.
"""

import glob
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time

APP = "VIctory Together"
GAME_EXE = "game_scarlett_master.exe"
DEFAULT_PORT = 47770
CONFIG_DIR = os.path.join(os.environ.get("XDG_CONFIG_HOME", os.path.expanduser("~/.config")), "victory-together")
DATA_DIR = os.path.join(os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")), "victory-together")
SETTINGS = os.path.join(CONFIG_DIR, "settings.json")
PREFIX = os.path.join(DATA_DIR, "prefix")
LOGS = os.path.join(DATA_DIR, "logs")

DEFAULTS = {
    "game_dir": "",
    # "xmem": a VIctory xmem folder with the multiplayer addons (its run.sh);
    # "revictory": this release's victory.exe under Proton or Wine.
    "engine": "revictory",
    "xmem_dir": "",
    "runner": "",  # a proton or wine path; empty: the first found
    "victory_exe": os.path.join(DATA_DIR, "victory.exe"),
    "prepare": True,
    "extra": "",
    "mp": False,
    "mp_role": "join",
    "mp_name": "",
    "mp_addr": "",
    "mp_port": str(DEFAULT_PORT),
    # Joining a dedicated server: play on its shared save (taken before the game starts,
    # sent back by the game after each save).
    "mp_shared_save": True,
    "server_port": str(DEFAULT_PORT),
    "server_name": "VIctory Together server",
    "tab": "0",
}


# ---------------------------------------------------------------- settings

def load():
    s = dict(DEFAULTS)
    try:
        with open(SETTINGS, encoding="utf-8") as f:
            s.update({k: v for k, v in json.load(f).items() if k in DEFAULTS})
    except (OSError, ValueError):
        pass
    if not s["mp_name"]:
        s["mp_name"] = os.environ.get("USER", "Player")[:24]
    # Found by themselves the first time: an xmem folder, and the game its run.conf names.
    if not s["xmem_dir"]:
        s["xmem_dir"] = find_xmem()
        if s["xmem_dir"] and not os.path.exists(SETTINGS):
            s["engine"] = "xmem"
    if not s["game_dir"] and s["xmem_dir"]:
        s["game_dir"] = xmem_game_dir(s["xmem_dir"])
    return s


def save(s):
    os.makedirs(CONFIG_DIR, exist_ok=True)
    tmp = SETTINGS + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(s, f, indent=2)
    os.replace(tmp, SETTINGS)


def problem(s):
    """What stops a run, in words; None when it can start."""
    if not s["game_dir"] or not os.path.isfile(os.path.join(s["game_dir"], GAME_EXE)):
        return f"Choose the game folder (the one with {GAME_EXE})."
    if s["engine"] == "xmem":
        if not os.path.isfile(os.path.join(s["xmem_dir"], "run.sh")):
            return "Choose your VIctory xmem folder (the one with run.sh)."
    else:
        if not os.path.isfile(s["victory_exe"]):
            return f"victory.exe was not found at {s['victory_exe']} (run the installer again)."
        if not runner_path(s):
            return "No Proton or Wine was found. Install Proton (Steam) or GE-Proton, or Wine with vkd3d-proton."
    if s["mp"]:
        if not s["mp_name"].strip():
            return "Multiplayer needs a player name."
        if s["mp_role"] == "join" and not s["mp_addr"].strip():
            return "Joining needs the host's or server's address."
        if not port_ok(s["mp_port"]):
            return "The UDP port is a number from 1 to 65535."
    return None


def port_ok(p):
    try:
        return 0 < int(str(p).strip()) < 65536
    except ValueError:
        return False


# ---------------------------------------------------------------- runners

def steam_roots():
    roots = []
    for p in ("~/.steam/root", "~/.steam/steam", "~/.local/share/Steam",
              "~/.var/app/com.valvesoftware.Steam/data/Steam"):
        p = os.path.realpath(os.path.expanduser(p))
        if os.path.isdir(p) and p not in roots:
            roots.append(p)
    return roots


def find_runners():
    """(label, path) for each Proton and Wine found, newest Proton first."""
    found = []
    for root in steam_roots():
        pattern_sets = [os.path.join(root, "compatibilitytools.d", "*", "proton"),
                        os.path.join(root, "steamapps", "common", "Proton*", "proton")]
        for pattern in pattern_sets:
            for p in sorted(glob.glob(pattern), reverse=True):
                label = os.path.basename(os.path.dirname(p))
                # (A Proton for another CPU, such as GE-Proton's aarch64 build, cannot run here.)
                if "aarch64" in label.lower() or "arm64" in label.lower():
                    continue
                if all(p != q for _, q in found):
                    found.append((label, p))
    # GE-Proton (custom tools) before Valve's; within each, the highest name first.
    found.sort(key=lambda lp: lp[0].lower(), reverse=True)
    found.sort(key=lambda lp: "GE" not in lp[0])
    wine = shutil.which("wine64") or shutil.which("wine")
    if wine:
        found.append(("Wine (" + wine + ")", wine))
    return found


def runner_path(s):
    if s["runner"] and os.path.isfile(s["runner"]):
        return s["runner"]
    runners = find_runners()
    return runners[0][1] if runners else None


def is_proton(path):
    return os.path.basename(path) == "proton"


def windows_path(p):
    """A Unix path as Wine sees it (the Z: drive)."""
    return "Z:" + os.path.abspath(p).replace("/", "\\")


def mp_settings(s):
    """The multiplayer variables, as the Windows launcher passes them."""
    if not s["mp"]:
        return []
    out = [("VICTORY_MP", "1"), ("VICTORY_MP_MODE", s["mp_role"]), ("VICTORY_MP_NAME", s["mp_name"].strip()),
           ("VICTORY_MP_PORT", str(s["mp_port"]).strip()),
           ("VICTORY_MP_PUPPETS", "1"), ("VICTORY_MP_SPAWNTEST", "1"), ("VICTORY_CHEATS", "1")]
    if s["mp_addr"].strip():
        out.append(("VICTORY_MP_ADDR", s["mp_addr"].strip()))
    if s["mp_role"] == "join" and s["mp_shared_save"]:
        out.append(("VICTORY_MP_SHARED_SAVE", "1"))
    return out


def extra_settings(text):
    out = []
    for part in text.replace("\n", ";").split(";"):
        if "=" in part:
            k, v = part.split("=", 1)
            if k.strip():
                out.append((k.strip(), v.strip()))
    return out


def xmem_command(s):
    """xmem's own run.sh, with the settings after the mode (it clears VICTORY_* from the environment)."""
    args = [os.path.join(s["xmem_dir"], "run.sh"), "play"]
    if not s["prepare"]:
        args.append("VICTORY_WARM=0")
    args += [f"{k}={v}" for k, v in mp_settings(s) + extra_settings(s["extra"])]
    env = dict(os.environ)
    env["GAME"] = os.path.abspath(s["game_dir"])
    return args, env


def play_command(s):
    """The command and environment that play with these settings."""
    if s["engine"] == "xmem":
        return xmem_command(s)
    runner = runner_path(s)
    args = ["launch", "--game", windows_path(os.path.join(s["game_dir"], GAME_EXE)),
            "--prepare" if s["prepare"] else "--no-prepare"]
    if s["mp"]:
        args += ["--mp", s["mp_role"], "--name", s["mp_name"].strip(),
                 "--port", str(s["mp_port"]).strip()]
        if s["mp_addr"].strip():
            args += ["--addr", s["mp_addr"].strip()]
    else:
        args += ["--mp", "off"]
    args += ["--extra", s["extra"], "--shared-save", "on" if s["mp_shared_save"] else "off"]
    env = dict(os.environ)
    os.makedirs(PREFIX, exist_ok=True)
    # The game's data (and so its saves) in a known place, for the SAVES tab.
    env["VICTORY_DATA_DIR"] = windows_path(os.path.join(DATA_DIR, "data"))
    if is_proton(runner):
        env["STEAM_COMPAT_DATA_PATH"] = PREFIX
        roots = steam_roots()
        env.setdefault("STEAM_COMPAT_CLIENT_INSTALL_PATH", roots[0] if roots else os.path.expanduser("~/.steam/root"))
        cmd = [runner, "run", s["victory_exe"]] + args
    else:
        env["WINEPREFIX"] = os.path.join(PREFIX, "pfx")
        # D3D12 through vkd3d-proton when it is installed in the prefix (Proton has its own).
        env.setdefault("WINEDLLOVERRIDES", "d3d12,d3d12core=n,b")
        cmd = [runner, s["victory_exe"]] + args
    return cmd, env


def work_dir(s):
    return s["xmem_dir"] if s["engine"] == "xmem" else s["game_dir"]


def server_command(s):
    exe = os.path.join(DATA_DIR, "bin", "victory-mp-server")
    if not os.path.isfile(exe):
        exe = shutil.which("victory-mp-server")
    if not exe:
        return None
    return [exe, "--port", str(s["server_port"]).strip(), "--name", s["server_name"],
            "--bans", os.path.join(DATA_DIR, "bans.txt")]


def log_path(kind):
    os.makedirs(LOGS, exist_ok=True)
    return os.path.join(LOGS, f"{kind}-{time.strftime('%Y%m%d-%H%M%S')}.log")


# ---------------------------------------------------------------- save packs
#
# The same packs as the Windows launcher's BACK UP SAVE / LOAD SAVE: a .zip of the
# title's saves folder (under saves/) with VICTORY-SAVE.txt (format, title, made, note).

PACK_MANIFEST = "VICTORY-SAVE.txt"
DEFAULT_TITLE = "7952987A"
PACK_MAX_BYTES = 512 << 20
BACKUPS = os.path.join(DATA_DIR, "backups")


def data_location(s):
    """Where the game keeps its data (the saves are in it) for the chosen engine."""
    if s["engine"] == "xmem" and s["xmem_dir"]:
        return os.path.join(s["xmem_dir"], "local", "data")
    return os.path.join(DATA_DIR, "data")


def saves_location(s):
    """(title, saves folder): the one title folder with saves in it, else the default title's."""
    data = data_location(s)
    titles = [t for t in (os.listdir(data) if os.path.isdir(data) else []) if os.path.isdir(os.path.join(data, t, "saves"))]
    title = titles[0] if len(titles) == 1 else DEFAULT_TITLE
    return title, os.path.join(data, title, "saves")


def _safe_part(part):
    ok = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_~%. ")
    return bool(part) and part not in (".", "..") and len(part) <= 255 and all(c in ok for c in part)


def pack_export(title, saves, out, note=""):
    import zipfile
    files = []
    for dirpath, _dirs, names in os.walk(saves):
        for n in names:
            full = os.path.join(dirpath, n)
            files.append((os.path.relpath(full, saves).replace(os.sep, "/"), full))
    if not files:
        raise RuntimeError(f"there are no saves at {saves} yet")
    files.sort()
    made = time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime())
    note = note.replace("\n", " ").replace("\r", " ")
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    tmp = out + ".part"
    total = 0
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(PACK_MANIFEST, f"format=1\ntitle={title}\nmade={made}\nnote={note}\nby=VIctory Together\n")
        for rel, full in files:
            z.write(full, "saves/" + rel)
            total += os.path.getsize(full)
    os.replace(tmp, out)
    return {"title": title, "made": made, "note": note, "files": len(files), "bytes": total}


def pack_read(path):
    """The pack's manifest and files (relative to saves/), checked; raises on anything wrong."""
    import zipfile
    info = {"title": "", "made": "", "note": "", "files": 0, "bytes": 0}
    files = []
    with zipfile.ZipFile(path) as z:
        entries = z.infolist()
        if len(entries) > 20000 or sum(e.file_size for e in entries) > PACK_MAX_BYTES:
            raise RuntimeError("the pack is too big to be a save pack")
        for e in entries:
            if e.flag_bits & 1:
                raise RuntimeError(f"{e.filename} is encrypted")
            if e.filename == PACK_MANIFEST:
                for line in z.read(e).decode("utf-8", "replace").splitlines():
                    k, _, val = line.partition("=")
                    if k == "format" and val.strip() != "1":
                        raise RuntimeError(f"a save pack of a newer kind (format {val}); update the launcher")
                    if k in ("title", "made", "note"):
                        info[k] = val.strip()
            elif e.filename.endswith("/"):
                continue
            elif e.filename.startswith("saves/"):
                rel = e.filename[len("saves/"):]
                if not rel or not all(_safe_part(p) for p in rel.split("/")):
                    raise RuntimeError(f"the pack names a file it must not: {e.filename}")
                data = z.read(e)  # (checks the CRC)
                info["bytes"] += len(data)
                files.append((rel, data))
            else:
                raise RuntimeError(f"the pack has a file outside saves/: {e.filename}")
    if not files:
        raise RuntimeError("the pack has no saves in it")
    info["title"] = info["title"] or DEFAULT_TITLE
    if not _safe_part(info["title"]):
        raise RuntimeError(f"the pack names a title it must not: {info['title']}")
    info["files"] = len(files)
    return info, files


def pack_import(path, s):
    """Loads a pack in place of the saves (packing those into BACKUPS first). Returns (info, backup or None)."""
    info, files = pack_read(path)
    data = data_location(s)
    title_dir = os.path.join(data, info["title"])
    saves = os.path.join(title_dir, "saves")
    theirs = sorted({rel.split("/", 1)[0] for rel, _ in files if "/" in rel})
    ours = sorted(d for d in (os.listdir(saves) if os.path.isdir(saves) else []) if os.path.isdir(os.path.join(saves, d)))
    if len(theirs) == 1 and len(ours) == 1 and theirs != ours:
        files = [(ours[0] + rel[len(theirs[0]):] if rel.startswith(theirs[0] + "/") else rel, b) for rel, b in files]
    backup = None
    if os.path.isdir(saves) and any(fs for _, _, fs in os.walk(saves)):
        backup = os.path.join(BACKUPS, f"{info['title']}-before-load-{time.strftime('%Y%m%d-%H%M%S')}.zip")
        pack_export(info["title"], saves, backup, "kept before a save pack was loaded")
    incoming, outgoing = os.path.join(title_dir, "saves.loading"), os.path.join(title_dir, "saves.replaced")
    shutil.rmtree(incoming, ignore_errors=True)
    shutil.rmtree(outgoing, ignore_errors=True)
    for rel, b in files:
        p = os.path.join(incoming, *rel.split("/"))
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(b)
    if os.path.exists(saves):
        os.rename(saves, outgoing)
    try:
        os.rename(incoming, saves)
    except OSError:
        if os.path.exists(outgoing):
            os.rename(outgoing, saves)
        raise
    shutil.rmtree(outgoing, ignore_errors=True)
    return info, backup


def fetch_shared_save(host, port, timeout=8):
    """The server's shared save (the bytes of a save pack), None when it has none yet."""
    import socket
    with socket.create_connection((host, int(port)), timeout=timeout) as c:
        c.settimeout(20)
        c.sendall(b"VTS1 GET\n")
        f = c.makefile("rb")
        line = f.readline(200).decode("ascii", "replace").strip()
        if line == "NONE":
            return None
        if not line.startswith("OK "):
            raise RuntimeError(f"an odd answer from the server: {line}")
        n = int(line[3:])
        if n > 64 << 20:
            raise RuntimeError("the server's save is too big")
        data = f.read(n)
        if len(data) != n:
            raise RuntimeError("the server's save came short")
        return data


def take_shared_save(s, say):
    """Joining with the shared save on (xmem: the launcher does it; victory.exe launch does it
    for the ReVIctory engine): the server's save in place of the player's own."""
    if not (s["mp"] and s["mp_role"] == "join" and s["mp_shared_save"] and s["engine"] == "xmem"):
        return
    try:
        data = fetch_shared_save(s["mp_addr"].strip(), s["mp_port"])
    except (OSError, RuntimeError, ValueError) as e:
        say(f"The server's shared save could not be reached ({e}); playing on your own save.")
        return
    if data is None:
        say("The server has no shared save yet: you start on your own, and the game sends it yours.")
        return
    tmp = os.path.join(DATA_DIR, "shared-save.zip")
    os.makedirs(DATA_DIR, exist_ok=True)
    with open(tmp, "wb") as f:
        f.write(data)
    try:
        info, backup = pack_import(tmp, s)
        say(f"Took the server's shared save ({info['files']} files, made {info['made']})." + (f" Your own saves: {backup}" if backup else ""))
    except Exception as e:  # noqa: BLE001 (said to the user)
        say(f"The server's shared save could not be loaded ({e}); playing on your own save.")


def game_running():
    try:
        out = subprocess.run(["pgrep", "-f", "victory.exe"], capture_output=True, text=True).stdout
        return bool(out.strip())
    except OSError:
        return False


# ---------------------------------------------------------------- finding things

def find_xmem():
    """A VIctory xmem folder in the usual places (one with run.sh and .victory-root)."""
    home = os.path.expanduser("~")
    for cand in [os.path.join(home, "VIctory-xmem")] + sorted(glob.glob(os.path.join(home, "*"))) + sorted(glob.glob(os.path.join(home, "*", "*"))):
        if os.path.isfile(os.path.join(cand, "run.sh")) and os.path.exists(os.path.join(cand, ".victory-root")):
            return cand
    return ""


def xmem_game_dir(xmem_dir):
    """The GAME= that xmem's run.conf names."""
    try:
        with open(os.path.join(xmem_dir, "run.conf"), encoding="utf-8") as f:
            for line in f:
                if line.startswith("GAME="):
                    return line[5:].strip().strip('"').strip("'")
    except OSError:
        pass
    return ""


def get_ge_proton(say):
    """Downloads the newest GE-Proton for this CPU (x86_64) into Steam's compatibilitytools.d."""
    import tarfile
    import urllib.request
    api = "https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases/latest"
    with urllib.request.urlopen(urllib.request.Request(api, headers={"User-Agent": "VIctoryTogether-launcher"}), timeout=30) as r:
        rel = json.load(r)
    asset = next((a for a in rel.get("assets", []) if a["name"].endswith("x86_64.tar.gz")), None)
    if not asset:
        raise RuntimeError("no x86_64 build in GE-Proton's newest release")
    dest = os.path.expanduser("~/.local/share/Steam/compatibilitytools.d")
    os.makedirs(dest, exist_ok=True)
    say(f"Downloading {asset['name']} ({asset['size'] >> 20} MB)...")
    tmp = os.path.join(dest, asset["name"] + ".part")
    urllib.request.urlretrieve(asset["browser_download_url"], tmp)
    say("Unpacking...")
    with tarfile.open(tmp) as t:
        for m in t.getmembers():
            if m.name.startswith("/") or ".." in m.name.split("/"):
                raise RuntimeError(f"an odd file in the download: {m.name}")
        t.extractall(dest)
    os.remove(tmp)
    say(f"Installed {rel.get('tag_name')} into {dest}")


UPDATE_URL = "https://raw.githubusercontent.com/PigeonBoi69/VIctory-Together/main/linux/install.sh"


def update_command(s):
    env = dict(os.environ)
    if s["engine"] == "xmem" and s["xmem_dir"]:
        env["VT_XMEM_DIR"] = s["xmem_dir"]
    return ["bash", "-c", f"set -o pipefail; curl -fsSL {UPDATE_URL} | bash"], env


# ---------------------------------------------------------------- terminal

def cli_play(argv):
    s = load()
    i = 0
    while i < len(argv):
        a = argv[i]
        val = (lambda: argv[i + 1]) if i + 1 < len(argv) else (lambda: sys.exit(f"{a} needs a value"))
        if a == "--game":
            s["game_dir"] = os.path.abspath(os.path.expanduser(val())); i += 1
        elif a == "--runner":
            v = val(); i += 1
            pick = [p for label, p in find_runners() if v.lower() in label.lower()] if v in ("proton", "wine") else [v]
            if not pick:
                sys.exit(f"no {v} found")
            s["runner"] = pick[0]
        elif a == "--mp":
            v = val(); i += 1
            if v not in ("off", "join", "host"):
                sys.exit("--mp is off, join or host")
            s["mp"] = v != "off"
            if v != "off":
                s["mp_role"] = v
        elif a in ("--name", "--addr", "--port"):
            s["mp_" + a[2:]] = val(); i += 1
        elif a == "--engine":
            v = val(); i += 1
            if v not in ("xmem", "revictory"):
                sys.exit("--engine is xmem or revictory")
            s["engine"] = v
        elif a == "--xmem":
            s["xmem_dir"] = os.path.abspath(os.path.expanduser(val())); i += 1
            s["engine"] = "xmem"
        elif a == "--shared-save":
            s["mp_shared_save"] = val() != "off"; i += 1
        elif a == "--extra":
            s["extra"] = val(); i += 1
        elif a == "--prepare":
            s["prepare"] = True
        elif a == "--no-prepare":
            s["prepare"] = False
        else:
            sys.exit(f"unknown option {a}\n\n{__doc__}")
        i += 1
    why = problem(s)
    if why:
        sys.exit(why)
    save(s)
    take_shared_save(s, print)
    cmd, env = play_command(s)
    print("Running:", " ".join(cmd), flush=True)
    log = log_path("play")
    with open(log, "w", encoding="utf-8") as f:
        p = subprocess.Popen(cmd, env=env, cwd=work_dir(s), stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, errors="replace")
        for line in p.stdout:
            sys.stdout.write(line)
            f.write(line)
        code = p.wait()
    print(f"The game ended with {code}. Log: {log}")
    return code


def cli_server(argv):
    s = load()
    if "--port" in argv:
        s["server_port"] = argv[argv.index("--port") + 1]
    cmd = server_command(s)
    if not cmd:
        sys.exit("victory-mp-server was not found (run the installer again, or use the Docker server: see server/README.md).")
    os.makedirs(DATA_DIR, exist_ok=True)
    try:
        return subprocess.call(cmd)
    except KeyboardInterrupt:
        return 0


def cli_saves(argv):
    s = load()
    title, saves = saves_location(s)
    try:
        if argv[:1] == ["where"]:
            print(saves)
        elif argv[:1] == ["backup"] and len(argv) >= 2:
            info = pack_export(title, saves, os.path.abspath(argv[1]), " ".join(argv[2:]))
            print(f"{info['files']} files ({info['bytes'] // 1024} KB) of {title} packed into {argv[1]}")
        elif argv[:1] == ["info"] and len(argv) == 2:
            info, _ = pack_read(argv[1])
            print(f"title {info['title']}  made {info['made']}  files {info['files']}  ({info['bytes'] // 1024} KB)  note: {info['note']}")
        elif argv[:1] == ["load"] and len(argv) == 2:
            if game_running():
                sys.exit("The game is running: close it first.")
            info, backup = pack_import(argv[1], s)
            print(f"{info['files']} files loaded into {saves_location(s)[1]}")
            if backup:
                print(f"the saves it replaced: {backup}")
        else:
            sys.exit("usage: victory-together saves where | backup FILE [NOTE] | info FILE | load FILE")
    except (OSError, RuntimeError, ValueError) as e:
        sys.exit(f"{e}")
    return 0


def cli_settings():
    s = load()
    print(f"Settings: {SETTINGS}")
    for k in DEFAULTS:
        print(f"  {k} = {s[k]!r}")
    print("Runners found:")
    for label, p in find_runners():
        print(f"  {label}: {p}")
    print("Ready." if not problem(s) else f"Not ready: {problem(s)}")
    if not problem(s):
        print("Would run:", " ".join(play_command(s)[0]))


# ---------------------------------------------------------------- window

def gui():
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk

    s = load()
    root = tk.Tk()
    root.title(APP)
    root.minsize(640, 520)
    PINK, INK, BG, FIELD = "#ff6fa8", "#f4eef6", "#241b33", "#33284a"
    root.configure(bg=BG)
    style = ttk.Style(root)
    try:
        style.theme_use("clam")
    except tk.TclError:
        pass
    style.configure(".", background=BG, foreground=INK, fieldbackground=FIELD)
    style.configure("TNotebook", background=BG, borderwidth=0)
    style.configure("TNotebook.Tab", background=FIELD, foreground=INK, padding=(14, 6))
    style.map("TNotebook.Tab", background=[("selected", PINK)], foreground=[("selected", "#1a1325")])
    style.configure("TFrame", background=BG)
    style.configure("TLabel", background=BG, foreground=INK)
    style.configure("Dim.TLabel", foreground="#a99bb8")
    style.configure("Title.TLabel", font=("TkDefaultFont", 16, "bold"))
    style.configure("TCheckbutton", background=BG, foreground=INK)
    style.configure("TRadiobutton", background=BG, foreground=INK)
    style.configure("TButton", background=FIELD, foreground=INK, padding=6)
    style.configure("Play.TButton", background=PINK, foreground="#1a1325", font=("TkDefaultFont", 13, "bold"), padding=10)
    style.map("TButton", background=[("active", "#4a3b66")])
    style.map("Play.TButton", background=[("active", "#ff8fbd")])
    style.configure("TEntry", fieldbackground=FIELD, foreground=INK, insertcolor=INK)
    style.configure("TCombobox", fieldbackground=FIELD, foreground=INK, background=FIELD, arrowcolor=INK)
    style.map("TCombobox", fieldbackground=[("readonly", FIELD)], foreground=[("readonly", INK)],
              selectbackground=[("readonly", FIELD)], selectforeground=[("readonly", INK)])
    root.option_add("*TCombobox*Listbox.background", FIELD)
    root.option_add("*TCombobox*Listbox.foreground", INK)
    style.map("TCheckbutton", background=[("active", BG)], indicatorcolor=[("selected", PINK), ("!selected", FIELD)])
    style.map("TRadiobutton", background=[("active", BG)], indicatorcolor=[("selected", PINK), ("!selected", FIELD)])

    v = {k: (tk.BooleanVar(value=s[k]) if isinstance(DEFAULTS[k], bool) else tk.StringVar(value=str(s[k])))
         for k in DEFAULTS}
    runners = find_runners()
    labels = [label for label, _ in runners]
    by_label = dict(runners)
    current = next((label for label, p in runners if p == s["runner"]), labels[0] if labels else "")
    runner_choice = tk.StringVar(value=current)

    def gather():
        for k in DEFAULTS:
            if k != "tab":
                s[k] = v[k].get()
        s["runner"] = by_label.get(runner_choice.get(), s["runner"])
        return s

    head = ttk.Frame(root, padding=(16, 12, 16, 0))
    head.pack(fill="x")
    ttk.Label(head, text=APP, style="Title.TLabel").pack(side="left")
    ttk.Label(head, text="  alpha multiplayer for ReVIctory", style="Dim.TLabel").pack(side="left")

    book = ttk.Notebook(root)
    book.pack(fill="both", expand=True, padx=16, pady=10)

    def row(parent, r, label, widget, note=None):
        ttk.Label(parent, text=label).grid(row=r, column=0, sticky="w", pady=4, padx=(0, 10))
        widget.grid(row=r, column=1, sticky="we", pady=4)
        if note:
            ttk.Label(parent, text=note, style="Dim.TLabel").grid(row=r, column=2, sticky="w", padx=8)

    # Game
    game = ttk.Frame(book, padding=14)
    game.columnconfigure(1, weight=1)
    book.add(game, text="GAME")
    gd = ttk.Frame(game)
    gd.columnconfigure(0, weight=1)
    ttk.Entry(gd, textvariable=v["game_dir"]).grid(row=0, column=0, sticky="we")

    def browse():
        d = filedialog.askdirectory(title=f"The game folder (with {GAME_EXE})", initialdir=v["game_dir"].get() or os.path.expanduser("~"))
        if d:
            v["game_dir"].set(d)
            refresh()
    ttk.Button(gd, text="Browse", command=browse).grid(row=0, column=1, padx=(6, 0))
    row(game, 0, "Game folder", gd)
    engines = ttk.Frame(game)
    ttk.Radiobutton(engines, text="VIctory xmem (your folder)", value="xmem", variable=v["engine"], command=lambda: refresh()).pack(side="left")
    ttk.Radiobutton(engines, text="ReVIctory (Proton)", value="revictory", variable=v["engine"], command=lambda: refresh()).pack(side="left", padx=12)
    row(game, 1, "Engine", engines)
    xd = ttk.Frame(game)
    xd.columnconfigure(0, weight=1)
    ttk.Entry(xd, textvariable=v["xmem_dir"]).grid(row=0, column=0, sticky="we")

    def browse_xmem():
        d = filedialog.askdirectory(title="Your VIctory xmem folder (with run.sh)", initialdir=v["xmem_dir"].get() or os.path.expanduser("~"))
        if d:
            v["xmem_dir"].set(d)
            refresh()
    ttk.Button(xd, text="Browse", command=browse_xmem).grid(row=0, column=1, padx=(6, 0))
    xmem_label = ttk.Label(game, text="xmem folder")
    xmem_label.grid(row=2, column=0, sticky="w", pady=4, padx=(0, 10))
    xd.grid(row=2, column=1, sticky="we", pady=4)
    combo = ttk.Combobox(game, textvariable=runner_choice, values=labels, state="readonly")
    runner_label = ttk.Label(game, text="Runner")
    runner_label.grid(row=3, column=0, sticky="w", pady=4, padx=(0, 10))
    combo.grid(row=3, column=1, sticky="we", pady=4)
    engine_note = ttk.Label(game, text="", style="Dim.TLabel", wraplength=520)
    engine_note.grid(row=4, column=1, sticky="w")
    ttk.Checkbutton(game, text="Translate and warm shaders before playing", variable=v["prepare"]).grid(row=5, column=1, sticky="w", pady=8)
    row(game, 6, "Launch overrides", ttk.Entry(game, textvariable=v["extra"]))
    ttk.Label(game, text="VICTORY_* settings (KEY=VALUE; KEY=VALUE).",
              style="Dim.TLabel").grid(row=7, column=1, sticky="w")
    tools = ttk.Frame(game)
    tools.grid(row=8, column=1, sticky="w", pady=(16, 0))
    proton_btn = ttk.Button(tools, text="GET GE-PROTON")
    proton_btn.pack(side="left")
    update_btn = ttk.Button(tools, text="UPDATE VICTORY TOGETHER")
    update_btn.pack(side="left", padx=8)

    # Saves
    sv = ttk.Frame(book, padding=14)
    sv.columnconfigure(1, weight=1)
    ttk.Label(sv, text="Back up your game saves, share them, or load a friend's to skip to where they are.",
              style="Dim.TLabel", wraplength=560).grid(row=0, column=0, columnspan=2, sticky="w")
    saves_where = ttk.Label(sv, text="", wraplength=560)
    saves_where.grid(row=1, column=0, columnspan=2, sticky="w", pady=(8, 8))
    sbtn = ttk.Frame(sv)
    sbtn.grid(row=2, column=0, columnspan=2, sticky="w")
    backup_btn = ttk.Button(sbtn, text="BACK UP SAVE")
    backup_btn.pack(side="left")
    load_btn = ttk.Button(sbtn, text="LOAD SAVE")
    load_btn.pack(side="left", padx=8)
    open_btn = ttk.Button(sbtn, text="OPEN SAVES FOLDER")
    open_btn.pack(side="left")
    ttk.Label(sv, text="Loading a save pack replaces your saves; the ones it replaces are packed into the backups first:",
              style="Dim.TLabel", wraplength=560).grid(row=3, column=0, columnspan=2, sticky="w", pady=(14, 4))
    backups_list = tk.Listbox(sv, height=6, bg="#16101f", fg=INK, relief="flat", highlightthickness=0, selectbackground=PINK)
    backups_list.grid(row=4, column=0, columnspan=2, sticky="we")
    restore_btn = ttk.Button(sv, text="LOAD THE SELECTED BACKUP")
    restore_btn.grid(row=5, column=0, columnspan=2, sticky="w", pady=6)

    # Multiplayer
    mp = ttk.Frame(book, padding=14)
    mp.columnconfigure(1, weight=1)
    book.add(mp, text="MULTIPLAYER")
    ttk.Checkbutton(mp, text="Enable multiplayer (experimental)", variable=v["mp"], command=lambda: refresh()).grid(row=0, column=0, columnspan=2, sticky="w")
    roles = ttk.Frame(mp)
    ttk.Radiobutton(roles, text="Join a friend or server", value="join", variable=v["mp_role"], command=lambda: refresh()).pack(side="left")
    ttk.Radiobutton(roles, text="Host a session", value="host", variable=v["mp_role"], command=lambda: refresh()).pack(side="left", padx=12)
    row(mp, 1, "Role", roles)
    row(mp, 2, "Player name", ttk.Entry(mp, textvariable=v["mp_name"]))
    addr_label = ttk.Label(mp, text="Address")
    addr_label.grid(row=3, column=0, sticky="w", pady=4)
    ttk.Entry(mp, textvariable=v["mp_addr"]).grid(row=3, column=1, sticky="we", pady=4)
    row(mp, 4, "UDP port", ttk.Entry(mp, textvariable=v["mp_port"], width=8))
    ttk.Checkbutton(mp, text="Use the server's shared save (joining a dedicated server)", variable=v["mp_shared_save"]).grid(row=11, column=0, columnspan=2, sticky="w", pady=(10, 0))
    mp_note = ttk.Label(mp, text="", style="Dim.TLabel", wraplength=560)
    mp_note.grid(row=5, column=0, columnspan=2, sticky="w", pady=(8, 14))

    ttk.Separator(mp).grid(row=6, column=0, columnspan=2, sticky="we", pady=6)
    ttk.Label(mp, text="DEDICATED SERVER", style="Dim.TLabel").grid(row=7, column=0, sticky="w")
    row(mp, 8, "Server name", ttk.Entry(mp, textvariable=v["server_name"]))
    row(mp, 9, "Server port", ttk.Entry(mp, textvariable=v["server_port"], width=8))
    server_btn = ttk.Button(mp, text="RUN DEDICATED SERVER")
    server_btn.grid(row=10, column=1, sticky="w", pady=6)

    # Log
    logf = ttk.Frame(book, padding=8)
    book.add(logf, text="LOG")
    book.insert(logf, sv, text="SAVES")
    text = tk.Text(logf, bg="#16101f", fg=INK, insertbackground=INK, wrap="word", relief="flat", font=("monospace", 9))
    text.pack(fill="both", expand=True)

    def out(line):
        def put():
            text.insert("end", line if line.endswith("\n") else line + "\n")
            text.see("end")
        root.after(0, put)

    # Bottom
    foot = ttk.Frame(root, padding=(16, 0, 16, 14))
    foot.pack(fill="x")
    status = ttk.Label(foot, text="", style="Dim.TLabel", wraplength=420)
    status.pack(side="left", fill="x", expand=True)
    play_btn = ttk.Button(foot, text="▶  PLAY", style="Play.TButton")
    play_btn.pack(side="right")
    stop_btn = ttk.Button(foot, text="STOP")

    state = {"game": None, "server": None, "busy": False}

    def refresh(*_):
        gather()
        xmem = s["engine"] == "xmem"
        for w in (xmem_label, xd):
            w.grid() if xmem else w.grid_remove()
        for w in (runner_label, combo):
            w.grid_remove() if xmem else w.grid()
        engine_note.configure(text="Your xmem build with the multiplayer addons (VIctory-Together-xmem); it runs through its own run.sh and run.conf."
                              if xmem else "GE-Proton or Proton (Steam) recommended; Wine needs vkd3d-proton in the prefix.")
        addr_label.configure(text="Address" if s["mp_role"] == "join" else "Listen on (blank: all)")
        why = problem(s)
        if s["mp"] and s["mp_role"] == "host":
            mp_note.configure(text=f"Friends join this PC's address on UDP port {s['mp_port']}. Forward it on your router, or use a VPN such as Tailscale.")
        elif s["mp"]:
            mp_note.configure(text="Join a friend's session or a dedicated server. On this PC's own server, the address is 127.0.0.1.")
        else:
            mp_note.configure(text="Off: the game starts as it always does.")
        if state["game"]:
            status.configure(text="The game is running (its output is on the LOG tab).")
            stop_btn.pack(side="right", padx=8)
        else:
            status.configure(text=why or ("Ready." + (" Multiplayer on." if s["mp"] else "")))
            stop_btn.pack_forget()
        play_btn.state(["disabled"] if (why or state["game"] or state["busy"]) else ["!disabled"])
        server_btn.configure(text="STOP SERVER" if state["server"] else "RUN DEDICATED SERVER")
        proton_btn.pack(side="left", before=update_btn) if (not xmem and not any(is_proton(p) for _, p in find_runners())) else proton_btn.pack_forget()
        for b in (backup_btn, load_btn, restore_btn, update_btn, proton_btn):
            b.state(["disabled"] if (state["game"] or state["busy"]) else ["!disabled"])
        title, saves = saves_location(s)
        n = sum(len(fs) for _, _, fs in os.walk(saves)) if os.path.isdir(saves) else 0
        saves_where.configure(text=f"Your saves ({n} files): {saves}" if n else f"No saves yet at {saves}: play until the game saves.")
        have = sorted(glob.glob(os.path.join(BACKUPS, "*.zip")), reverse=True)
        if list(backups_list.get(0, "end")) != [os.path.basename(p) for p in have]:
            backups_list.delete(0, "end")
            for p in have:
                backups_list.insert("end", os.path.basename(p))

    for var in v.values():
        var.trace_add("write", lambda *_: root.after_idle(refresh))
    runner_choice.trace_add("write", lambda *_: root.after_idle(refresh))

    def pump(proc, name, log, done):
        with open(log, "w", encoding="utf-8") as f:
            for line in proc.stdout:
                f.write(line)
                f.flush()
                out(line)
        code = proc.wait()
        out(f"--- {name} ended with {code} (log: {log})")
        root.after(0, lambda: done(code))

    def play():
        gather()
        why = problem(s)
        if why:
            messagebox.showwarning(APP, why)
            return
        save(s)
        take_shared_save(s, out)
        cmd, env = play_command(s)
        out("$ " + " ".join(cmd))
        try:
            proc = subprocess.Popen(cmd, env=env, cwd=work_dir(s), stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)
        except OSError as e:
            messagebox.showerror(APP, f"The game could not start: {e}")
            return
        state["game"] = proc
        book.select(logf)

        def done(code):
            state["game"] = None
            refresh()
            if code not in (0, -signal.SIGTERM, -signal.SIGKILL):
                messagebox.showwarning(APP, f"The game ended with {code}. What it said is on the LOG tab.")
        threading.Thread(target=pump, args=(proc, "The game", log_path("play"), done), daemon=True).start()
        refresh()

    def stop():
        proc = state["game"]
        if not proc:
            return
        out("--- stopping the game")
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except OSError:
            pass

        def hard():
            if state["game"] is proc and proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except OSError:
                    pass
        root.after(8000, hard)

    def background(name, work):
        """Runs work(say) on a thread, its lines on the LOG tab."""
        state["busy"] = True
        book.select(logf)
        refresh()

        def run():
            try:
                work(out)
                out(f"--- {name}: done")
            except Exception as e:  # noqa: BLE001 (shown to the user)
                out(f"--- {name} failed: {e}")
                root.after(0, lambda: messagebox.showerror(APP, f"{name} failed: {e}"))
            finally:
                state["busy"] = False
                root.after(0, refresh)
        threading.Thread(target=run, daemon=True).start()

    def get_proton():
        def work(say):
            get_ge_proton(say)
            new = find_runners()
            root.after(0, lambda: (combo.configure(values=[lab for lab, _ in new]), by_label.update(dict(new)),
                                   runner_choice.set(new[0][0] if new else "")))
        background("Getting GE-Proton", work)

    def update():
        gather()
        save(s)
        cmd, env = update_command(s)

        def work(say):
            p = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
            for line in p.stdout:
                say(line.rstrip("\n"))
            if p.wait() != 0:
                raise RuntimeError("the installer stopped (see the LOG tab)")
            say("Updated. Close and open the launcher to use the new one.")
        background("Updating", work)

    def backup_save():
        gather()
        title, saves = saves_location(s)
        if not os.path.isdir(saves):
            messagebox.showwarning(APP, f"There are no game saves yet (looked in {saves}).")
            return
        out_path = filedialog.asksaveasfilename(title="Back up your game saves", defaultextension=".zip",
                                                initialfile=f"VIctory-save-{time.strftime('%Y%m%d-%H%M%S')}.zip",
                                                filetypes=[("Save packs", "*.zip")])
        if not out_path:
            return
        try:
            info = pack_export(title, saves, out_path)
        except (OSError, RuntimeError) as e:
            messagebox.showerror(APP, f"The saves could not be packed: {e}")
            return
        messagebox.showinfo(APP, f"Your saves ({info['files']} files) are in\n{out_path}\n\nKeep it as a backup, or give it to a friend: they load it with LOAD SAVE.")
        refresh()

    def load_pack(path):
        if game_running() or state["game"]:
            messagebox.showwarning(APP, "The game is running: close it first.")
            return
        try:
            info, _ = pack_read(path)
        except Exception as e:  # noqa: BLE001 (shown to the user)
            messagebox.showerror(APP, f"{e}")
            return
        made = f", made {info['made']}" if info["made"] else ""
        note = f"\nNote: {info['note']}" if info["note"] else ""
        if not messagebox.askyesno(APP, f"Load this save pack?\n\n{os.path.basename(path)} ({info['files']} files{made}){note}\n\n"
                                        f"It replaces your game saves. Your current saves are packed into\n{BACKUPS}\nfirst."):
            return
        try:
            _, backup = pack_import(path, gather())
        except Exception as e:  # noqa: BLE001 (shown to the user)
            messagebox.showerror(APP, f"The save pack was not loaded: {e}\n\nYour saves are as they were.")
            return
        kept = f"\n\nYour previous saves: {backup}" if backup else ""
        messagebox.showinfo(APP, f"Loaded {info['files']} files. Start the game and load the save from its menu.{kept}")
        refresh()

    def load_save():
        path = filedialog.askopenfilename(title="Load a save pack", filetypes=[("Save packs", "*.zip"), ("All files", "*")])
        if path:
            load_pack(path)

    def restore():
        sel = backups_list.curselection()
        if sel:
            load_pack(os.path.join(BACKUPS, backups_list.get(sel[0])))

    def open_saves():
        _, saves = saves_location(gather())
        os.makedirs(saves, exist_ok=True)
        subprocess.Popen(["xdg-open", saves], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def server():
        if state["server"]:
            state["server"].send_signal(signal.SIGINT)
            try:
                state["server"].stdin.write("quit\n")
                state["server"].stdin.flush()
            except (OSError, ValueError):
                pass
            return
        gather()
        if not port_ok(s["server_port"]):
            messagebox.showwarning(APP, "The server port is a number from 1 to 65535.")
            return
        save(s)
        cmd = server_command(s)
        if not cmd:
            messagebox.showwarning(APP, "victory-mp-server was not found. Run the installer again, or use the Docker server (server/README.md).")
            return
        out("$ " + " ".join(cmd))
        proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, errors="replace")
        state["server"] = proc

        def done(code):
            state["server"] = None
            refresh()
        threading.Thread(target=pump, args=(proc, "The server", log_path("server"), done), daemon=True).start()
        book.select(logf)
        refresh()

    play_btn.configure(command=play)
    stop_btn.configure(command=stop)
    server_btn.configure(command=server)
    proton_btn.configure(command=get_proton)
    update_btn.configure(command=update)
    backup_btn.configure(command=backup_save)
    load_btn.configure(command=load_save)
    restore_btn.configure(command=restore)
    open_btn.configure(command=open_saves)

    def close():
        gather()
        save(s)
        if state["server"]:
            state["server"].terminate()
        root.destroy()
    root.protocol("WM_DELETE_WINDOW", close)
    try:
        book.select(min(int(s["tab"]), 2))
    except (ValueError, tk.TclError):
        pass
    book.bind("<<NotebookTabChanged>>", lambda _e: s.update(tab=str(book.index("current"))))
    refresh()
    if not s["game_dir"]:
        status.configure(text=f"Choose the game folder (the one with {GAME_EXE}) on the GAME tab.")
    root.mainloop()


def main():
    argv = sys.argv[1:]
    if argv and argv[0] in ("-h", "--help", "help"):
        print(__doc__)
        return 0
    if argv and argv[0] == "play":
        return cli_play(argv[1:])
    if argv and argv[0] == "server":
        return cli_server(argv[1:])
    if argv and argv[0] == "settings":
        cli_settings()
        return 0
    if argv and argv[0] == "saves":
        return cli_saves(argv[1:])
    if argv and argv[0] == "get-proton":
        get_ge_proton(print)
        return 0
    if argv and argv[0] == "update":
        cmd, env = update_command(load())
        return subprocess.call(cmd, env=env)
    if argv:
        print(f"unknown command {argv[0]}\n\n{__doc__}")
        return 2
    if not (os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")):
        print("No display: use the terminal commands.\n\n" + __doc__)
        return 2
    try:
        import tkinter  # noqa: F401
    except ImportError:
        print("Tk is not installed (on Debian/Ubuntu: sudo apt install python3-tk; Fedora: python3-tkinter;\n"
              "Arch: tk). The terminal commands work without it:\n\n" + __doc__)
        return 2
    gui()
    return 0


if __name__ == "__main__":
    sys.exit(main())
