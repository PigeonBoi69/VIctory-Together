# Multiplayer (experimental): feasibility and plan

Status: **Phase 0, a plan only.** Nothing here is built. Everything is opt-in
(`VICTORY_MP=1` plus a launcher toggle) and off by default; with it off the
layer behaves as it does today.

Scope: private sessions between friends who each have their own copy of the
game, on a LAN or a server the host runs. No public servers, no
anti-cheat/licence handling, no game files or dumps in the repo.

## 1. The short version

The title is single-player and has no multiplayer code to switch on. So this is
a **presence mod**: each copy keeps playing its own single-player world, and
we send each other where the players are. What a copy then does with a remote
player comes in three steps of rising cost:

| Step | What you see | Needs new reverse engineering? |
|------|--------------|--------------------------------|
| A. Player list | Names, ping, distance in the F3 HUD / F1 menu | Only the local player's **position** (one struct offset) |
| B. Markers | A name tag over the remote player on screen | Position **and** the camera (view/projection) |
| C. Remote ped | A character that walks about, then a car | Yes, a lot: ped creation, driving it, cleanup |

Everything in A needs the player's coordinates, which this repo does not yet
have (see 3). The network part (phase 2) needs no game knowledge at all.

**Recommendation:** build the UDP layer and launcher section first (phases 1
and 2, safe, testable without the game), then do **step A** only. Decide on B
and C after a log has proven A works. C is a research project, not a feature
you can count on.

## 2. What exists today (read from the code)

- **Launcher** (`apps/victory/src/launcher.rs`, `launcher/choices.rs`,
  `launcher/window.rs`). `Choices` holds the toggles; `own()` writes
  `launcher.txt` (`key=value` lines), `read()` parses it, `settings()` returns
  the `VICTORY_*` variables the game process gets (`cmd.env(k, v)` in
  `one()`). The launcher already spawns the game as a child process, so
  there is no need for a second launcher: a "Multiplayer" section in the
  existing window is enough. Tests live next to it (`choices.rs`, `window.rs`,
  `launcher.rs`).
- **How the project changes the game** (`crates/victory-hle/src/title_cheats.rs`).
  Table of `Check { what, at, hex }`: the game's own code bytes at known image
  offsets are compared at load (`same_code`, TLS thunks accounted for); a
  feature whose bytes differ is not offered. Calls are made either on a game
  thread that owns the task queues (`hand_to_game` through `+0x2e5b80`,
  phase 4) or directly on the game's update thread, reached through the
  settings update hook `update_point()`. Known: player ped `[+0xab56e38]`,
  player vehicle `[+0xab760c8]`, entity id at ped `+0x9c`, forward vector
  at ped `+0x50` (used by the vehicle spawner, 10 m ahead, 2 m up).
- **Overlay** (`crates/victory-gpu/src/overlay/feed.rs`, `ui.rs`). egui. The
  game side talks to it through `feed::*` statics. `feed::publish(name, rows)`
  adds a named section of `(label, value)` rows to the HUD with no UI code,
  which is enough for a player list. A Cheats tab exists behind
  `feed::cheats_enabled()`.
- **Network policy** (`crates/victory-hle/src/modules/net.rs`). Vets what the
  *title* imports from Winsock/WinHTTP: non-loopback connects, sends and
  lookups fail, binds are narrowed to loopback. That is import resolution
  (`docs/architecture.md`, "Import resolution"), so code **we** run in our own
  thread, using Rust's `std::net`, reaches the host's Winsock directly and is
  not affected. I have not run this to prove it; Phase 2's loopback test and a
  first real two-machine test do. The policy for the game's own traffic stays
  as it is; we add nothing to the title's import table.

## 3. What the existing code can and cannot do

**Can already do**
- Find the local player's ped and vehicle (`[+0xab56e38]`, `[+0xab760c8]`).
- Run code on the game's update thread (`update_point`) and verify the game's
  code bytes first.
- Show text from the game side in the HUD (`feed::publish`).
- Read a value from game memory safely (`peek` in `title_settings`,
  `ReadProcessMemory` on ourselves).

**Cannot do yet (unknown in this repo)**
1. **The player's world position and heading.** Only the forward vector
   (`ped+0x50`) is documented. Position is probably in a transform near it, or
   reachable through the ped's physics/frame object, but no offset is recorded.
2. **Vehicle state** (position, heading, model, seat). Only the vehicle pointer
   and kind byte (`+0xfa`) are known.
3. **The camera / view-projection**, needed to put a marker over a player.
   Alternatively the overlay could draw an edge-of-screen arrow from the
   camera *heading* alone, which is much less to find.
4. **Creating a ped.** No ped factory, model-load request, or "make AI"
   path is known. The only entity creation we call is the vehicle spawner
   (`+0x3011d30`), and it is a vehicle, not a ped.
5. **Moving a created ped each frame**, its animation state, and removing it
   cleanly (pools, streaming, script ownership).
6. **A shared world.** Each copy simulates its own traffic, pedestrians, time
   and mission state. Only the map is the same. Players see each other in a
   world that otherwise does not agree (different cars, time, weather).
   Time and weather can be synced with the existing cheat calls
   (`+0x30139e0`, `+0x23720a0`), which is cheap, but it is not authority over
   anything else.

## 4. What it takes to show a second player

1. **Read the local transform** each game update (position, heading, speed,
   in-vehicle flag, vehicle model hash). Step 1: find the offsets.
2. **Send it** (section 5).
3. **Receive and interpolate** other players on our own thread.
4. **Present** it: A) HUD rows, B) screen marker, C) a ped.
5. For C, per remote player, on the game's update thread:
   create a ped of a fixed model, keep a handle, each frame set position and
   heading (or give it a "go to" order with the game's AI, which would animate
   walking for free but lags behind), switch on and off cleanly on join and
   leave, and delete it if the player leaves or the world changes (loading a
   save, mission change). Every one of these is a function nobody has found
   in this repo yet. A bad call here is a crash.

The same "compare the code bytes, refuse if different, log that it ran"
pattern from `title_cheats.rs` applies to each new call.

## 5. Network design

Transport: UDP, our own code in a separate thread (and optionally a separate
helper process) with `std::net`, so no new dependencies are needed. Private
sessions only; optional passphrase to keep strangers out of a port-forwarded
host.

Topology: **host as hub** (star). Clients send to the host, the host relays
every player's state to every other player. Works on a LAN, and over the
Internet with one port forward on the host (or Tailscale/ZeroTier/VPN for
nobody to forward anything). A tiny dedicated server for a machine that
does not play (the Docker case) is the same host code as a binary.

Packet header (little endian): `magic u16 "VM"`, `version u8`, `kind u8`,
`player id u8`, `sequence u16`, `ack u16`. Kinds: `Join`, `Welcome`
(assigns the id, lists players), `Leave`, `Ping`/`Pong`, `State`, later
`Chat`, `Kick`. Anything not matching magic and version is dropped.

State snapshot (about 40 bytes): position 3 x f32 (or i32 millimetres),
heading u16, speed u16, flags (on foot / in vehicle / driver), vehicle model
hash u64, tick u32. Name and model are sent once in `Join`/`Welcome`, not every
packet. No reliability layer for `State`: newer replaces older, old
sequence numbers are dropped (this also handles reordering). `Join`,
`Leave`, `Chat`, `Kick` are retried until acknowledged.

Tick rate: **20 Hz send**, independent of the game's 15-20 fps. The game thread
only writes the newest local transform into a shared slot; the network thread
sends it on its own clock. That keeps a slow frame from slowing the network.

Interpolation: render remote players about **100 ms in the past**
(two snapshots in hand), linear for position, shortest-arc for heading,
short extrapolation (at most ~250 ms) when a packet is late, then hold. A
teleport (large jump, e.g. fast travel) snaps instead of sliding.

Bandwidth: 20 Hz x 40 B x N players is small; the host fans out to N-1
peers. No concern for a handful of friends.

Security: the layer talks only to the address the user entered, accepts
packets only from known peers once joined, and ignores anything malformed.
No attempt to reach a third-party service.

## 6. Testing without a second copy of the game

One copy commits ~30 GB, so two copies on one 32 GB PC is out. Plan:
- `victory-mp` is a normal crate with **no game calls**; its protocol,
  interpolation, and host/client logic are unit-tested.
- A headless binary acts as a server and as a scripted "bot" player that
  walks a circle, so a real game run sees a remote player without a second
  game. Loopback tests with simulated loss, reordering and duplication.
- Game-side code reads a **mock** local transform in tests; the real offsets
  are only exercised in a real run with a log.

## 7. Risks

- **Offsets unverified.** Nothing in `title_cheats.rs` has been confirmed in a
  logged run (your note). Treat every game-side call as unproven until a log
  line shows it ran. A different build of the game makes the checks refuse,
  which is the intended failure.
- **Crashes.** Calling creation/deletion functions from the wrong thread or
  wrong time corrupts pools. This is why C is last and goes through the
  update hook only.
- **Divergent worlds.** Players will see different traffic, time, weather and
  mission state. Sync of time/weather is feasible; the rest is not.
- **Performance.** 15-20 fps already; a second ped plus the overlay rows is
  small but must be measured. The network thread must never block the game.
- **Saves.** Any entity we create must not enter the save. Unknown until C is
  studied; another reason it is last.
- **NAT.** The host needs a reachable UDP port; a VPN avoids it.
- **Legal/ethical lines:** private friend sessions only; nothing that
  touches protections, anti-cheat or others' services.

## 8. Phases and what each needs from you

| Phase | Content | Needs from you |
|-------|---------|----------------|
| 1 | Launcher "Multiplayer" section; `VICTORY_MP_*` variables; tests | nothing |
| 2 | `crates/victory-mp` plus headless server/bot; loopback loss/reorder tests | nothing |
| 3A | Read local position; send; player list in the HUD | **approval to inspect game memory/code** (below) |
| 3B | Edge arrows/markers | camera data: approval to inspect again |
| 3C | Remote ped, later vehicle | approval to inspect, a lot of time, may not be feasible |
| 4 | Chat, F1 player list, kick/ban, reconnect, launcher status | nothing |

**What step 3A would need to read, so you can say yes or no.** I would not
open anything in the game folder. The smallest thing is either of:
1. In a run of yours, read the ped's memory (`[+0xab56e38]`, ~0x200 bytes) a
   few times while you stand still, walk, and turn, and log the floats that
   change (live process memory through our own `ReadProcessMemory`, not the
   game's files); or
2. Disassemble the vehicle spawner (`+0x3011d30`, already in the repo's
   comments) from the loaded image to see which fields it reads for "10 m in
   front of the player".
Option 1 is the lighter one. Both read the game's code or memory, so I will not
do either until you say yes.

## 9. Hosting

Nothing is needed from you now. Later, for a machine that does not play, a
`victory-mp-server` binary can be shipped with a small `Dockerfile` (one UDP
port, no state, no persistence). A friend-hosted game needs only the host's
UDP port forwarded, or a VPN.

## 10. Decision for you

1. OK to go ahead with phases 1 and 2 (no game contact)?
2. Is step A (player list) the right first goal, with B and C only after it
   works in a log?
3. For step A, may I read the ped's live memory as in 8.1 (and when)?
