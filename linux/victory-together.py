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
    victory-together --help

play's options: --game DIR, --engine xmem|revictory, --xmem DIR (your VIctory xmem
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
    args += ["--extra", s["extra"]]
    env = dict(os.environ)
    os.makedirs(PREFIX, exist_ok=True)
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

    state = {"game": None, "server": None}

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
            status.configure(text="The game is running.")
        else:
            status.configure(text=why or ("Ready." + (" Multiplayer on." if s["mp"] else "")))
        play_btn.state(["disabled"] if (why or state["game"]) else ["!disabled"])
        server_btn.configure(text="STOP SERVER" if state["server"] else "RUN DEDICATED SERVER")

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
        cmd, env = play_command(s)
        out("$ " + " ".join(cmd))
        try:
            proc = subprocess.Popen(cmd, env=env, cwd=work_dir(s), stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, text=True, errors="replace")
        except OSError as e:
            messagebox.showerror(APP, f"The game could not start: {e}")
            return
        state["game"] = proc
        book.select(logf)

        def done(code):
            state["game"] = None
            refresh()
            root.deiconify()
        threading.Thread(target=pump, args=(proc, "The game", log_path("play"), done), daemon=True).start()
        refresh()
        root.iconify()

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
    server_btn.configure(command=server)

    def close():
        gather()
        save(s)
        if state["server"]:
            state["server"].terminate()
        root.destroy()
    root.protocol("WM_DELETE_WINDOW", close)
    try:
        book.select(min(int(s["tab"]), 1))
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
