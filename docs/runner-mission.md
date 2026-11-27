# Runner mission (single player)

The second mission is played alone on the badge: a side-scroller in the spirit of Geometry Dash. The creature runs through a moving scene and jumps over obstacles. There are five screens of rising difficulty. **Status: built, deployed and played on a real HackGDL badge. In the first session the user cleared up to screen 3; screen 4 was reported as hard, which is the intended curve. Screen 5 has not been playtested. Offline play (after one successful load) was confirmed.**

## Who decides what

| Part | Owner | Why |
|---|---|---|
| Title, one-line story, backdrop of each screen, ground style, obstacle style, screen names | **The model** (Strands brain), from the creature's avatar (species, personality, what it wears, recent memories) and the owner's tastes | This is the creative part. |
| Obstacle layouts, speeds, lengths, physics, progress, rewards | **The engine** | The model cannot make a screen unwinnable or grant itself anything. |

The model answers with JSON that is forced into fixed vocabularies (`RunnerTheme::sanitized`): 8 backdrops (`stars clouds mountains city forest waves desert space`), 5 grounds, 5 obstacle styles, text capped, exactly five screens. Anything unusable falls back to a deterministic world built from keywords in the owner's tastes (English, Spanish, Japanese words) and then from the species. The result is labelled `strands` or `offline`.

## The five screens

| Screen | Speed (px/frame at 25 fps) | Length | Obstacle kinds | Groups |
|---|---|---|---|---|
| 1 | 2.5 | 1,375 px (22 s) | spike, block | single |
| 2 | 3.0 | 1,950 px (26 s) | + tall spike, twin spikes | single |
| 3 | 3.5 | 2,625 px (30 s) | + gap in the ground | up to 2 |
| 4 | 4.0 | 3,400 px (34 s) | + hanging block, triple spikes | up to 2 |
| 5 | 4.5 | 4,275 px (38 s) | + tower | up to 3 |

Typical obstacle counts for one world: 10, 17, 25, 33 and 50. Screen *n+1* unlocks after screen *n* is cleared. Clearing screen 1 gives the achievement **First Dash**; clearing all five gives **Runner Master**.

## Controls

Any button jumps (a press during a jump is buffered for about 5 frames). Hold BACK to leave a run. After a crash or a clear, input is ignored for 0.7 s to avoid accidental retries.

## Why every screen can be finished

* The physics is integer-only and deterministic (heights and speeds in 1/8 px), implemented twice: `crates/strandlings-core/src/runner.rs` and `firmware/core/fw_runner.c`.
* The generator adds obstacles group by group. A group is accepted only if an **exact solver** (dynamic programming over "standing at frame f") still finishes the screen with hitboxes inflated by 8 px, which leaves a few frames of timing slack for a human. Groups that cannot be jumped are rejected and retried calmer.
* Tests: 60 random worlds x 5 screens are solvable and replay as cleared with the inflated and the real hitboxes; doing nothing always dies; difficulty rises; generation is deterministic; the model output is sanitized; the pack stays under 5.5 KB.
* **Parity with the firmware:** `cargo test -p strandlings-core --test runner` writes `firmware/tests/runner_golden.txt` (levels and the solver's button presses). `make -C firmware test` replays them through the C physics and requires each screen to be cleared on the same frame. If the Rust physics or generator changes, regenerate with `UPDATE_GOLDEN=1` and rerun the C tests.

## API

| Call | Auth | Effect |
|---|---|---|
| `POST /api/device/{id}/runner/open` | device token | Returns the world and the progress. The first call creates the world with the model. |
| `POST /api/device/{id}/runner/result` `{level, cleared, progress}` | device token | Records a run. Screen *n+1* is refused until *n* is cleared. |
| `POST /api/owner/{id}/runner` `{tastes}` | owner token | New world from the owner's tastes. Progress is kept. The owner app has a field for it. |
| `POST /api/admin/devices/{id}/runner` `{tastes}` | presenter | Same, audited. |

Measured on AWS: creating a world with Bedrock took about 2 s from the API; the pack is about 1.8 KB.

## On the badge

The avatar is the creature composed with its outfit and shrunk 2:1 to 16x16 (four frames: two running, jump, crash). The backdrops are drawn in code with parallax, the obstacles in the world's style. The game renders at 25 fps. Network polling is paused during a run. The world is kept in RAM, so a screen can be replayed offline after one successful load, but a fresh boot needs the cloud once.

## Known limits

* Difficulty and fairness were checked with a solver and a naive reactive player, not with human playtests.
* The OLED is 1-bit, so scenery is line art.
* Results are recorded when a run ends; if the badge is offline at that moment the result is not retried.
