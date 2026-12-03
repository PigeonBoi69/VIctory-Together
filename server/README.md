# The dedicated multiplayer server

`victory-mp-server` is the hub for a multiplayer session. It is not a player
itself: every place in the session belongs to a friend's copy of the game.
It needs nothing from the game, so it runs on any PC, a NAS or a cheap
cloud box, on Windows or Linux, natively or in Docker.

Players join it from the launcher: on the **MULTIPLAYER** tab turn
multiplayer on, choose **Join a friend**, and enter the server's address and
port (47770 unless you changed it). If the server runs on your own PC, the
address is `127.0.0.1`.

For players outside your home network, forward **UDP 47770** on the router
to the machine that runs the server, or use a VPN such as Tailscale or
ZeroTier.

## The shared save

The server keeps the session's **shared game save**, so everyone plays the same story
instead of their own. With **Use the server's shared save** on (the launcher's
MULTIPLAYER tab, on by default when joining), PLAY first takes the server's save in place
of yours (yours is packed into the launcher's backups folder first, so LOAD SAVE brings
it back), and while you play, the game sends each save it writes back to the server; the
newest is kept. Someone who joins later starts from there.

It goes over **TCP** on the same port number (47770), so forward TCP 47770 as well as
UDP for players outside your network. Only a player who is in the session may send a
save, and only a real save pack is kept. The file is `world-save.zip` in the server's
folder (`/data` in Docker; `--save FILE` or `MP_SAVE` to choose, `off` to turn it off).

## Docker (recommended for an always-on server)

From this folder:

```sh
docker compose up -d        # build the image the first time, then start it
docker compose logs -f      # who joins and leaves
docker attach victory-mp    # commands: list, kick <id>, ban <id>  (detach: Ctrl-P Ctrl-Q)
docker compose down         # stop it
```

Settings go in `docker-compose.yml` as environment variables:

| Variable | Default | Meaning |
| --- | --- | --- |
| `MP_PORT` | `47770` | UDP port, on all addresses |
| `MP_BIND` | | A full `address:port` instead of `MP_PORT` |
| `MP_SERVER_NAME` | `VIctory server` | Shown in the log |
| `MP_MAX_PLAYERS` | `8` | 1 to 8 |
| `MP_ALLOW` | | A file of IP addresses; when set, only they may join |
| `MP_BANS` | `/data/bans.txt` | IP addresses turned away (`ban <id>` adds to it) |
| `MP_STATUS_SECS` | `300` | How often a status line is logged (0: never) |
| `MP_SAVE` | `/data/world-save.zip` | The shared save's file (`off`: none) |

The `data` folder beside the compose file is the container's `/data`, so
`data/allow.txt` and `data/bans.txt` live there. Both are read again when
they change. On Linux, run `sudo chown 10001 data` once if `ban` cannot
write the bans file (the server does not run as root).

Without compose:

```sh
docker build -f server/Dockerfile -t victory-mp-server .     # from the repository root
docker run -d --name victory-mp -p 47770:47770/udp -p 47770:47770/tcp -v "$PWD/data:/data" victory-mp-server
```

## Windows

The release zip has `victory-mp-server.exe` and `run-server.bat`: double-click
the .bat. The launcher can also start it: **MULTIPLAYER** tab, **RUN
DEDICATED SERVER** (it uses the port on that tab). Windows Firewall asks
once whether to let it receive on the network: allow it.

## Linux, natively

```sh
cargo build --release -p victory-mp --bin victory-mp-server
./target/release/victory-mp-server --port 47770
```

## Options

```
victory-mp-server [--bind 0.0.0.0:47770 | --port 47770] [--name NAME] [--max-players 8]
                  [--allow FILE] [--bans FILE] [--status-secs 60]
```

Typed commands: `list`, `kick <id>`, `ban <id>`, `quit`.

The protocol is this project's own (see `crates/victory-mp/src/proto.rs`).
It shares only where each player is; there are no accounts and nothing is
encrypted, so keep a public server private with `--allow`.
