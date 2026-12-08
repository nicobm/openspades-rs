# piqueserver vs. the Rust server: rust-anything analysis

This note records what `rust-anything` reported for piqueserver and what it
means for the Rust server in `src/server`. It is a comparison study, not a
commitment to port piqueserver line by line.

## Source

- Checkout: `https://github.com/piqueserver/piqueserver` at `3dfc0a6`.
- Runtime used for the live tests: piqueserver **1.4.2** (manylinux cp311
  wheel), protocol `GAME_VERSION = 3` (Ace of Spades 0.75).
- The client was validated live against it; see
  `src/crates/net/examples/probe.rs`.

## rust-anything analyze

| Metric | Value |
|---|---|
| Source files | 109 |
| Test files | 32 |
| Lines of Python | 14,574 |
| Units | 8 (2 ready, 5 caution, 1 blocked) |
| Whole-app shape | server |

Units and port waves:

| Wave | Unit | LOC | Readiness | Notes |
|---|---|---|---|---|
| 0 | `pyspades/` | 2,723 | caution | protocol, player, server, collision, map generators; used by 4 units |
| 0 | `piqueserver/utils/` | 182 | ready | `_timeparse.py` only |
| 0 | `piqueserver/web/` | 0 | ready | empty |
| 0 | `doc/` | 65 | blocked | Sphinx `eval`/dynamic code |
| 1 | `piqueserver/` + `core_commands/` | 4,058 | caution | import cycle: port together |
| 2 | `piqueserver/game_modes/` | 1,637 | caution | CTF/TC/arena/babel/... |
| 2 | `piqueserver/scripts/` | 5,909 | caution | 48 optional scripts |

Whole-app decisions worth keeping:

- `twisted` (6 units) and `enet` (2 units) have **no mapped crate**. We already
  replaced both: `osp-enet` for the transport and plain threads/`std` for the
  server loop. No Python bridge is needed in the shipped server.
- `piqueserver/` and `core_commands/` import each other and must be treated as
  one piece.
- `game_modes/` and `scripts/` are wave 2: rules and optional administration,
  not the transport.
- `doc/`, `irc`, `ssh`, `web` and GeoIP are out of scope for the game server.

## rust-anything profile

A representative workload (`/tmp/bench_pq.py`) exercises the server path:
classic map generation + 8 KB map chunks, packet encode/decode for
`PositionData`, `OrientationData`, `InputData`, `WeaponInput`, `ChatMessage`,
`BlockAction`, a 32-player `WorldUpdate` and a CTF `StateData`, collision
helpers, server-identifier helpers and zlib.

Command:

```sh
rust-anything profile /tmp/piqueserver -- /tmp/pqvenv/bin/python /tmp/bench_pq.py
```

Result:

```json
{"total_ms": 9773.8, "repo_pct": 0, "hot": []}
```

`repo_pct` is 0 and there are no hot functions because the hot code is
**Cython**, not Python: `pyspades/contained.pyx`, `bytes.pyx`, `loaders.pyx`,
`packet.pyx`, `vxl.pyx`, `mapmaker.pyx` and `world.pyx` compile to native
extensions. The Python profiler cannot attribute their time to repo functions.

`cProfile -s tottime` on the same workload shows where the wall time goes:

| Entry | Time | What it is |
|---|---|---|
| `bench_pq.py:30` (`bench_map`) | 2.10 s | classic map generation + VXL compression (Cython) |
| `zlib.compress` | 1.99 s | map/payload compression |
| `bench_pq.py:46` (`bench_packets`) | 1.72 s | packet encode/decode (Cython) |
| `collision.distance_3d` | 0.39 s | pure Python |
| `collision.collision_3d` | 0.33 s | pure Python |
| `tools.make_server_identifier` | 0.32 s | pure Python |
| `tools.get_server_details` | 0.32 s | pure Python |
| `mapgenerator.read` | 0.20 s | Python loop over Cython chunks |
| `zlib.Compress.compress` | 0.17 s | native |
| `str.format`, `math.fabs`, `ipaddress` | < 0.35 s | pure Python |

The pure-Python hot spots are small utilities, not the game loop. The packet
codec and voxel map generation are already compiled.

## Conclusions

1. **Do not port piqueserver unit by unit into the game.** The server in
   `src/server` should keep the Rust architecture (authoritative `World`,
   rules, bots, `EnetServer`) and port *behavior* from the pure-Python units
   where parity matters.
2. **Speed will not come from replacing the Cython packet/map code.** Rust
   wins come from removing Twisted/asyncio, the GIL, per-packet Python object
   churn and the Python loop around map chunks: fewer copies, contiguous
   buffers, a single tick thread and direct ENet.
3. **rust-anything is most useful for exact behavior of pure-Python units**:
   time parsing, CTF/TC rules, commands (`votekick`, `afk`, `timedmute`) and
   optional scripts. Those are where small semantic differences (Python
   division, unordered dict iteration, `int` overflow) can break parity.
4. **Wire compatibility is already proven** against a live piqueserver. Keep
   the probe as the regression oracle and add golden packet cases; no Python
   bridge belongs in the shipped binary.

## Recommended port order with rust-anything

The port crate stays in `/tmp/piqueserver/rust/` as a comparison lab; only
validated logic is translated into `src/server`.

1. `piqueserver/utils/_timeparse.py` — ready, 3 bridgeable exports and a test
   file; validates the `record --from-tests -- pytest` pipeline end to end.
2. `piqueserver/game_modes/ctf.py` and `tc.py` — exact capture, round and
   territory rules. Record instance behavior with real server/player objects
   and add cases for respawn, capture limits and round resets.
3. `piqueserver/core_commands/` — vote, team and moderation commands that we
   want in the local server.
4. Optional scripts only when requested (`votekick`, `afk`, `timedmute`).

Skip: `twisted`, `enet`, IRC, SSH, web, docs, GeoIP.

## Performance benchmark plan

When the Rust server MVP lands, compare it with piqueserver on the same host:

| Metric | Method |
|---|---|
| Tick time p50/p95 | server histogram over 60 s |
| CPU per client | `getrusage` / `/proc` while N clients idle and while moving |
| Map generation | time to VXL + zlib for seed 0 |
| Packet throughput | encode/decode N `WorldUpdate` + `StateData` packets |
| Memory | RSS after 60 s with 32 bots |
| Join latency | connect → `StateData` → spawn |

Targets: a 32-bot/16-client tick under 16.6 ms p95, map generation under
100 ms, and no per-tick allocations proportional to the player count.

## Pilot port: `_timeparse.py`

`piqueserver/utils/_timeparse.py` was ported through the full rust-anything
pipeline in an isolated lab (`/tmp/timeparse-lab`, not committed): analyze,
bridge (`pyo3`, end state `scaffold`), record, port, build, diff, bench, gate.

| Step | Result |
|---|---|
| Unit size | 137 lines of Python, 1 export (`timeparse`) |
| Recording | 366 cases (149 captured from the unit's own test suite) |
| Coverage | 79 of 79 original lines reached (100%) |
| `diff` | 366/366 cases match |
| Held-out check | 22 fresh + 50 perturbed inputs match |
| `gate` | passed (fmt, clippy, tests, no unsafe, no panics) |
| `bench` | **1.9x faster** than Python, PyO3 crossing included |

The first recording had 189 generated cases that threw because the parameter
has no type hint; python.md's rule lets the PyO3 bindings' `TypeError` match
those error cases. The two Twisted helpers in the same unit (`as_future`,
`as_deferred`) were kept in Python: they are asyncio/Twisted glue, not logic
worth porting.

Conclusion: rust-anything is a good fit for the pure-Python server utilities
and rules. The port itself is not a performance hotspot, but it is faster and
gives exact behavior, so the parsing logic can be translated into the Rust
server when duration commands (`mute`, `ban`, votes) are implemented.

