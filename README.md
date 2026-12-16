# bevy-tick-check-running-schedule

This repro shows a Bevy system that misses everything added or changed before its first run:
`Added<T>`, `Changed<T>` and `Res::is_changed` all find nothing. It happens to a system that has
never run, in a schedule that was running at two change tick checks in a row.

The bug: change ticks are `u32`, and a periodic check clamps old ticks so that no age overflows.
The check finds systems through the `Schedules` resource, and a schedule is taken out of that
resource while it runs. The check is made from inside a running schedule, so every check passes
some schedules over:

1. Every [`CHECK_TICK_THRESHOLD`][threshold] ticks (518,400,000),
   [`World::check_change_ticks`][world-check] clamps every tick older than `MAX_CHANGE_AGE`, each
   system's `last_run` among them. `MAX_CHANGE_AGE` is `u32::MAX - (2 * CHECK_TICK_THRESHOLD - 1)`,
   so after a check an age has two thresholds less one tick left before it overflows. Every
   check has to see every tick: [`Tick::check_tick`][check-tick] "assumes that `age` has not
   overflowed `u32::MAX` before".
2. For systems, the check [goes to the `Schedules` resource][world-check-schedules], and
   [`Schedules::check_change_ticks`][schedules-check] walks the schedules stored in it.
3. [`World::try_schedule_scope`][scope] removes a schedule from `Schedules`, calls a closure and
   puts the schedule back. [`World::run_schedule`][run-schedule] and `try_run_schedule` run the
   schedule inside that scope. A running schedule is therefore not in `Schedules`, as the
   resource's [doc comment][schedules-doc] says.
4. The check is made by [`Schedule::run`][schedule-run], before anything else. So the schedule
   that makes the check is out of `Schedules`, and so is every schedule up the stack. In an `App`
   that always includes `Main`, whose exclusive system [`Main::run_main`][run-main] runs `First`
   to `Last`. When `Update` makes the check, `Main` and `Update` are both passed over.
5. A system that has never run starts at the maximum age
   ([`last_run = change_tick - MAX_CHANGE_AGE`][last-run-init]), so that its first run sees
   everything. Every check should clamp it back to that age. Passed over by two checks in a row,
   it has aged two more thresholds and its age has wrapped past `u32::MAX` to nearly zero.
   [`Tick::is_newer_than`][is-newer] then takes it for a system that ran a moment ago, and at its
   first run nothing from before that moment counts as added or changed.

Nothing reports it. The check [warns][warn] about each system it clamps
(`System '…' has not run for 3258167296 ticks`), and a system it passes over gets no warning.

Bevy's own [comment][threshold] sizes the threshold at an hour of 1000 ticks a frame at 144
frames a second. In a game engine built on Bevy 0.20, the main world spent 74,000 to 120,000
ticks a second at 60 frames a second, which is a check every 72 to 117 minutes.

`baseline/` builds against bevyengine/bevy `main` at [`268ac0f`][rev] (2026-12-15). `fix/` builds
against the same commit plus the fix below, on branch `tick-check-running-schedules` of
[Whocares66-Dev/bevy](https://github.com/Whocares66-Dev/bevy). Both binaries compile the same
`shared/repro.rs`.

## How it works

Three entities with a `Marker` component and a `Settings` resource are created before the first
frame. Each schedule of the scene has a probe: a system behind a run condition that is false
until the last frame, with an `Added<Marker>` query, a `Changed<Marker>` query and a
`Res<Settings>`. At its first run a probe should see all three entities and the resource.

The app is headless and runs four frames:

1. Frame 1 initializes every system. No probe runs.
2. In frames 2 and 3 an exclusive system spends `CHECK_TICK_THRESHOLD` ticks by calling
   `World::increment_change_tick` in a loop. That stands in for an hour or two of frames, which
   spend the same ticks one system run at a time. The next schedule to start makes the check.
3. Frame 4 turns the run condition on, and the probes run for the first time.

An observer of `CheckChangeTicks` records each check and the schedules that were out of
`Schedules` when it was made (`Schedules::get_temporarily_removed`). There are two scenes:

- `--scene world`: a plain `World` with three schedules. `Outer` has the exclusive system that
  spends the ticks and another that calls `world.run_schedule(Nested)`, so `Nested` makes both
  checks while `Outer` runs. `Idle` runs after `Outer` each frame and is the control: it is
  stored in `Schedules` at both checks.
- `--scene app`: an `App` with no plugins, driven by `App::update`, with a probe in `Main`,
  `First`, `PreUpdate`, `Update`, `PostUpdate` and `Last`. The ticks are spent in
  `RunFixedMainLoop`, which `Main::run_main` runs just before `Update`, so `Update` makes both
  checks while `Main` runs. The other four schedules are the controls.

A binary exits with 0 when every probe saw everything, 1 when a probe did not, and 2 when the
scene did not go as planned (not exactly two checks, or no probe ran).

## Usage

```sh
./scripts/repro.sh                 # baseline and fix, both scenes
./scripts/repro.sh baseline        # one variant
SCENES=app ./scripts/repro.sh

cargo run --release -p repro-baseline -- --scene world
cargo run --release -p repro-fix -- --help
```

The script prints a table and leaves one log per run in `results/`. It exits with 0 when the
baseline exits with 1 and the fix with 0 in every scene.

## Results

The runs are deterministic and take a few milliseconds each in a release build.

| Variant | Scene | Probes | Wrong | Exit code |
| --- | --- | ---: | ---: | ---: |
| baseline | world | 3 | 2 | 1 |
| baseline | app | 6 | 2 | 1 |
| fix | world | 3 | 0 | 0 |
| fix | app | 6 | 0 | 0 |

On the baseline, the probes of the schedules that were running at both checks see nothing, and
the controls in the same world see everything:

```text
baseline, scene world: 3 entities and a resource created at tick 1, a check is due every 518400000 ticks
frame 1: every system initialized, no probe has run
frame 2: check at tick 518400008, made while running: Nested, Outer
frame 3: check at tick 1036800014, made while running: Nested, Outer
frame 4: the probes run for the first time, tick 1036800026
  Outer      running at 2 of 2 checks   Added 0 of 3   Changed 0 of 3   Res::is_changed false   WRONG
  Nested     running at 2 of 2 checks   Added 0 of 3   Changed 0 of 3   Res::is_changed false   WRONG
  Idle       running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
baseline: FAIL, 2 of 3 probes missed what was created before their first run
```

```text
baseline, scene app: 3 entities and a resource created at tick 1, a check is due every 518400000 ticks
frame 1: every system initialized, no probe has run
frame 2: check at tick 518400019, made while running: Main, Update
frame 3: check at tick 1036800032, made while running: Main, Update
frame 4: the probes run for the first time, tick 1036800057
  Main       running at 2 of 2 checks   Added 0 of 3   Changed 0 of 3   Res::is_changed false   WRONG
  First      running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
  PreUpdate  running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
  Update     running at 2 of 2 checks   Added 0 of 3   Changed 0 of 3   Res::is_changed false   WRONG
  PostUpdate running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
  Last       running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
baseline: FAIL, 2 of 6 probes missed what was created before their first run
```

With the fix the checks are made at the same ticks, while the same schedules run, and every
probe sees everything:

```text
fix, scene world: 3 entities and a resource created at tick 1, a check is due every 518400000 ticks
frame 1: every system initialized, no probe has run
frame 2: check at tick 518400008, made while running: Nested, Outer
frame 3: check at tick 1036800014, made while running: Nested, Outer
frame 4: the probes run for the first time, tick 1036800026
  Outer      running at 2 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
  Nested     running at 2 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
  Idle       running at 0 of 2 checks   Added 3 of 3   Changed 3 of 3   Res::is_changed true    ok
fix: PASS, all 3 probes saw what was created before their first run
```

## Where the defect lies

This is a Bevy bug, not misuse. The `app` scene uses only `App::update`, Bevy's own schedules and
`run_if`. Which nested schedule makes a check depends on where in the frame the threshold falls,
so any of them can be the one passed over, and `Main` is passed over by every check that a
schedule inside it makes.

Sub-apps have the same gap. Each `World` counts and checks its own ticks, and a sub-app runs its
schedules through the same `World` methods ([`SubApp::run_default_schedule`][sub-app]). The
render world nests four deep: its update schedule runs [`Render`][render-order], whose
`render_system` runs [`RenderGraph`][render-graph], whose `camera_driver` runs
[each camera's schedule][camera-driver]. [`ExtractSchedule`][extract] and the
[fixed main loop][fixed] go through the same scope.

A search of upstream issues and pull requests found no report of this. The open PR
[bevyengine/bevy#26501][pr-26501] ("Compact old change ticks instead of clamping them") notes it
in passing: "A running schedule is missing from `Schedules`, so its systems were skipped." That
PR replaces clamping altogether and moves the check to the end of the outermost schedule.

## The fix

The [fix][fix-commit] checks a schedule when `try_schedule_scope` puts it back, if a check was
made while it was out:

```rust
let last_check_tick = self.last_check_tick;

let value = f(self, &mut schedule);

// A check made during `f` could not see this schedule, which was not in `Schedules`,
// so its systems are checked now. They are checked against the current tick, since
// some of them may have run since that check.
if self.last_check_tick != last_check_tick {
    schedule.check_change_ticks(CheckChangeTicks(self.change_tick()));
}
```

The scope is where a schedule leaves `Schedules`, so it covers the schedule that makes the check,
every schedule up the stack, and a schedule that a scope holds without running it. A running
schedule can't be checked any earlier: its executor holds its systems until the run returns.

The systems are checked against the current tick, not the tick of the check that passed them
over. A system that ran after that check is newer than its tick, and `Tick::check_tick` would
take the wrapped difference for a huge age and clamp the system to the maximum age.

The schedule is checked later than the rest of the world by no more than the remainder of its
own run. Until then [`Tick::is_newer_than`][is-newer] clamps the ages it compares, so a
`last_run` that is not clamped yet gives the same answers as a clamped one.

The change is in `World`, so sub-apps and the render world are covered. The commit adds a unit
test, `change_tick_scan_checks_running_schedules`, which fails on `268ac0f` and passes with the
fix. It also checks that a system which ran after a check does not see old changes again.
`cargo test -p bevy_ecs` passes (1047 unit tests and 491 doc tests) and
`cargo clippy -p bevy_ecs --all-targets` reports nothing for `bevy_ecs`.

## Notes

- A schedule that is not stored in `Schedules` at all, such as one kept in a resource and run
  with `Schedule::run`, is outside the check on both variants. Bevy documents a
  [`CheckChangeTicks` observer][observer] for that case.
- The repro reaches the threshold by calling `World::increment_change_tick` 518,400,000 times.
  In a debug build the loops take about five seconds; a release build folds them away.

[rev]: https://github.com/bevyengine/bevy/tree/268ac0f7cb1ed7cd36163256f6db20902d293315
[threshold]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/change_detection/mod.rs#L13-L26
[world-check]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/world/mod.rs#L3386-L3417
[world-check-schedules]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/world/mod.rs#L3407-L3409
[schedules-check]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/schedule/schedule.rs#L160-L180
[schedules-doc]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/schedule/schedule.rs#L49-L59
[scope]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/world/mod.rs#L3925-L3946
[run-schedule]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/world/mod.rs#L4019-L4021
[schedule-run]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/schedule/schedule.rs#L596-L600
[run-main]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_app/src/main_schedule.rs#L288-L302
[last-run-init]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/system/function_system.rs#L929
[is-newer]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/change_detection/tick.rs#L57-L67
[check-tick]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/change_detection/tick.rs#L80-L90
[warn]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/system/system.rs#L216-L229
[observer]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_ecs/src/change_detection/tick.rs#L234-L260
[sub-app]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_app/src/sub_app.rs#L145-L152
[render-order]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_render/src/lib.rs#L517-L523
[render-graph]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_render/src/renderer/mod.rs#L94
[camera-driver]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_core_pipeline/src/schedule.rs#L238
[extract]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_extract/src/extract_plugin.rs#L136-L141
[fixed]: https://github.com/bevyengine/bevy/blob/268ac0f7cb1ed7cd36163256f6db20902d293315/crates/bevy_time/src/fixed.rs#L250-L255
[pr-26501]: https://github.com/bevyengine/bevy/pull/26501
[fix-commit]: https://github.com/Whocares66-Dev/bevy/commit/7c45ab234305c6896c38de1713eaa8e5ae9ae252
