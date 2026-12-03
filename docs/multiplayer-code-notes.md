# Multiplayer: what the code probe found about peds (2026-12-02)

Read-only findings from `VICTORY_MP_CODEPROBE` (`crates/victory-hle/src/mp_code.rs`) on one
logged run: addresses are image offsets (`+0x...`), and *what they do* was read off the running
game's own code, not from any file. Nothing here is called yet. No code bytes are stored in the
repo; `title_cheats.rs`-style byte checks come before any call. **Unverified until a log shows a
call working.**

## The player's ped

| What | Where |
|------|-------|
| The player's ped (a reference-counted pointer) | global `[+0xab56e38]` |
| Clear it (release, zero) | `+0x27fa0e0` |
| Set it (assign through `+0x5302dc0`, then `+0x56fad50`, then register the id) | `+0x56fad00(ped)` |
| Callers of the setter: a player-switch routine, one more, a thunk | `+0x104bc70`, `+0x24a5b10`, `+0x56faca0` |

`+0x104bc70(ped, request)` is *called by the player spawn path* and contains the branch that
calls the setter: **calling the player spawn path may make the new ped the player.**

## Creating a ped (the chain)

| Step | Function | Notes |
|------|----------|-------|
| Class | vtable `+0x62f7170`; constructor `+0x1fae9d0(this, flags)` | one caller: `CreatePed` |
| `CreatePed` | `+0x24a5cf0(model index, u16, bool, bool, 4 bytes on the stack)` | refuses model index `0x3fffff` (none); takes a slot from the ped pool (lock-free free list), constructs the ped, registers it in the list `[+0x99aad30]` (`+0x3f309e0`); returns the ped or null |
| Ped pool | global `[+0xabb6918]`, made by `+0x1d811a0` (size by name hash `0x8da12117`) | object words: storage, (capacity, element size), ...; slot 1 held the player |
| `SpawnPed` | `+0xdc3fb0(model index, &position (3 floats), brain or null, &request, flag)` | calls `CreatePed`, then `+0xb4a300` places and sets the ped up; with a null brain it takes the path that makes a default one (`+0x2a6520`) |
| Wrapper | `+0xdc3f60(&request, flag)` | reads the model index from request+0xc and the position from request+0x54 |
| Player spawn | `+0x24a6520(model index, &position, &request)` | builds a brain from a second pool `[+0x99aaff8]`, calls `SpawnPed`, then `+0x104bc70` (**may set the player**) |
| Request builder | `+0x2363a00(&byte, model index, &matrix 64 bytes, &position)` | fills a request on its stack (default initialisers `+0x87f790`, `+0x51e87f0`, `+0x55fef0`): u16 type 1 at +0, byte 1 at +8, the 64-byte matrix at +0x10, -1 at +0x78, byte 1 at +0x60, model index `0x3fffff` at +0xc; then calls `+0x24a6520` |
| Player create | `+0x26738d0(&position, model hash)` | if the player exists, moves it; else model hash to index through `+0xbf810` (as the vehicle cheats do), builds an identity matrix and calls the builder; callers `+0x21b77c0`, `+0x28822c0` |

## Where a ped's position is (found earlier, `mp_game.rs`)

ped+0x40/0x50/0x60 rows (right, forward, up), +0x70 position local to a 32 m cell, cell index at +0x7c.

## Not known yet

- A ped model hash or index to use for a remote player (the player's own comes through the
  callers of `+0x26738d0`).
- Which fields of the request `SpawnPed` needs beyond what the builder sets; whether a ped made
  without a brain, outside a mission or population manager, behaves (animates, stays).
- How a remote ped is moved each frame (writing its transform is probably not enough: physics,
  streaming and the AI each have their own copy) and removed cleanly (the destroy path was not read).
- Whether the new ped would end up in a save.
