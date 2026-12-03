#!/usr/bin/env bash
# VIctory Together installer for Linux. Run:
#
#   curl -fsSL https://raw.githubusercontent.com/PigeonBoi69/VIctory-Together/main/linux/install.sh | bash
#
# It puts the newest release's launcher (victory-together, Python 3 + Tk), the Windows
# build it runs under Proton or Wine (victory.exe) and the native dedicated server
# (victory-mp-server) into ~/.local/share/victory-together, a `victory-together` command
# into ~/.local/bin, and a menu entry. Only this project's own release files are
# downloaded, and each is checked against the release's SHA256SUMS.txt. Nothing of the
# game is downloaded or changed; no root needed.
#
# Options, as environment variables:
#   VT_SERVER_ONLY=1        only the dedicated server (no game needed)
#   VT_VERSION=v0.1.0-alpha a particular release instead of the newest
#   VT_GAME_DIR=/path       the game folder, kept for the launcher
#   VT_XMEM_DIR=/path       your VIctory xmem folder (setup.sh done): it is switched to the
#                           xmem build with the multiplayer addons (VIctory-Together-xmem,
#                           branch `together`) and rebuilt with its build.sh; the launcher
#                           is set to use it
set -euo pipefail

REPO="PigeonBoi69/VIctory-Together"
XMEM_REPO="PigeonBoi69/VIctory-Together-xmem"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/victory-together"
BIN="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"

say() { printf '\033[36m%s\033[0m\n' "$*"; }
fail() { printf '\033[31m%s\033[0m\n' "$*" >&2; exit 1; }

say "VIctory Together - alpha multiplayer for ReVIctory (Linux)"
command -v curl >/dev/null || fail "curl is needed."
command -v sha256sum >/dev/null || fail "sha256sum (coreutils) is needed."

arch="$(uname -m)"
[ "$arch" = "x86_64" ] || fail "Only x86_64 is built for now (this is $arch). The Docker server builds anywhere: see server/README.md."

if [ -n "${VT_VERSION:-}" ]; then
    api="https://api.github.com/repos/$REPO/releases/tags/$VT_VERSION"
else
    api="https://api.github.com/repos/$REPO/releases?per_page=1"
fi
json="$(curl -fsSL -H 'User-Agent: VIctoryTogether-installer' "$api")" || fail "Could not reach GitHub for the release list."
tag="$(printf '%s' "$json" | grep -m1 '"tag_name"' | sed -E 's/.*"tag_name": *"([^"]+)".*/\1/')"
[ -n "$tag" ] || fail "No release of $REPO was found."
say "Release: $tag"

url_of() {
    printf '%s' "$json" | grep -o "\"browser_download_url\": *\"[^\"]*/$1\"" | head -n1 | sed -E 's/.*"(https[^"]+)"/\1/'
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

get() {
    local url; url="$(url_of "$1")"
    [ -n "$url" ] || fail "The release has no $1."
    say "  downloading $1"
    curl -fL --progress-bar -o "$tmp/$1" "$url"
    local want; want="$(grep -E "[ *]$1\$" "$tmp/SHA256SUMS.txt" | cut -d' ' -f1)"
    local have; have="$(sha256sum "$tmp/$1" | cut -d' ' -f1)"
    [ -n "$want" ] && [ "$want" = "$have" ] || fail "$1 does not match the release's SHA256SUMS.txt; nothing was installed."
}

url="$(url_of SHA256SUMS.txt)"; [ -n "$url" ] || fail "The release has no SHA256SUMS.txt."
curl -fsSL -o "$tmp/SHA256SUMS.txt" "$url"

get victory-mp-server-linux-x86_64
if [ "${VT_SERVER_ONLY:-}" != "1" ]; then
    get victory.exe
    get victory-together.py
fi

mkdir -p "$DATA/bin" "$BIN" "$APPS"
install -m 755 "$tmp/victory-mp-server-linux-x86_64" "$DATA/bin/victory-mp-server"
ln -sf "$DATA/bin/victory-mp-server" "$BIN/victory-mp-server"

if [ "${VT_SERVER_ONLY:-}" != "1" ]; then
    install -m 644 "$tmp/victory.exe" "$DATA/victory.exe"
    install -m 755 "$tmp/victory-together.py" "$DATA/victory-together.py"
    ln -sf "$DATA/victory-together.py" "$BIN/victory-together"
    cat > "$APPS/victory-together.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=VIctory Together
Comment=Alpha multiplayer for ReVIctory
Exec=python3 "$DATA/victory-together.py"
Icon=applications-games
Terminal=false
Categories=Game;
EOF
    if [ -n "${VT_GAME_DIR:-}" ]; then
        python3 - "$VT_GAME_DIR" <<'PY' || true
import json, os, sys
d = os.path.join(os.environ.get("XDG_CONFIG_HOME", os.path.expanduser("~/.config")), "victory-together")
os.makedirs(d, exist_ok=True)
p = os.path.join(d, "settings.json")
try:
    s = json.load(open(p))
except Exception:
    s = {}
s["game_dir"] = os.path.abspath(sys.argv[1])
json.dump(s, open(p, "w"), indent=2)
PY
    fi
fi

if [ -n "${VT_XMEM_DIR:-}" ]; then
    X="$(cd "$VT_XMEM_DIR" 2>/dev/null && pwd)" || fail "VT_XMEM_DIR: no folder $VT_XMEM_DIR"
    [ -f "$X/run.sh" ] && [ -f "$X/build.sh" ] && [ -d "$X/.git" ] || fail "$X is not a VIctory xmem git folder (no run.sh, build.sh or .git)."
    command -v git >/dev/null || fail "git is needed."
    say "Switching $X to the xmem build with the multiplayer addons"
    if ! git -C "$X" diff --quiet || ! git -C "$X" diff --cached --quiet; then
        git -C "$X" stash push -q -m "before VIctory Together" && say "  (your local changes there are kept in: git stash list)"
    fi
    git -C "$X" remote get-url together >/dev/null 2>&1 || git -C "$X" remote add together "https://github.com/$XMEM_REPO.git"
    git -C "$X" fetch -q together || fail "Could not fetch $XMEM_REPO."
    git -C "$X" checkout -q -B together together/main
    python3 - "$X" <<'PY' || true
import json, os, sys
d = os.path.join(os.environ.get("XDG_CONFIG_HOME", os.path.expanduser("~/.config")), "victory-together")
os.makedirs(d, exist_ok=True)
p = os.path.join(d, "settings.json")
try:
    s = json.load(open(p))
except Exception:
    s = {}
s["engine"], s["xmem_dir"] = "xmem", sys.argv[1]
json.dump(s, open(p, "w"), indent=2)
PY
    say "  building (a few minutes)..."
    (cd "$X" && ./build.sh) || fail "build.sh failed in $X (its output is above); fix that and run ./build.sh there."
    say "  done: the launcher plays with $X (back to xmem's own: git -C $X checkout main)"
fi

say ""
say "Installed $tag into $DATA"
case ":$PATH:" in *":$BIN:"*) ;; *) say "(Add $BIN to your PATH to run the commands by name.)";; esac
if [ "${VT_SERVER_ONLY:-}" = "1" ]; then
    say "Start the server with:  victory-mp-server --port 47770   (players join on UDP 47770)"
else
    command -v python3 >/dev/null || say "Python 3 is needed for the launcher: install python3 (and python3-tk for its window)."
    python3 -c 'import tkinter' 2>/dev/null || say "For the launcher's window install Tk (Debian/Ubuntu: python3-tk, Fedora: python3-tkinter, Arch: tk); 'victory-together play' works without it."
    say "Next: open 'VIctory Together' from your menu (or run victory-together), choose the game"
    say "folder and a Proton (GE-Proton recommended), then the MULTIPLAYER tab, then PLAY."
    say "Back up your save first: the multiplayer addons are an alpha."
fi
