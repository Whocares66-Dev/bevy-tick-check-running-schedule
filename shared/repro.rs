//! Repro body shared by the `baseline` and `fix` binaries.
//!
//! Three entities and a resource are created before the first frame. Each
//! schedule of the scene has a probe: a system behind a run condition that is
//! false until the last frame, with an `Added<Marker>` query, a
//! `Changed<Marker>` query and a `Res<Settings>`. A system that runs for the
//! first time should see everything created before it.
//!
//! Frame 1 initializes every system. In frames 2 and 3 an exclusive system
//! spends `CHECK_TICK_THRESHOLD` ticks, so the schedule that starts next makes
//! the world's change tick check from its `Schedule::run`. Frame 4 turns the
//! run condition on and the probes run for the first time.
//!
//! - `--scene world`: a plain `World`. `Outer` has the exclusive system that
//!   spends the ticks and one that runs `Nested`, so both checks are made by
//!   `Nested` while `Outer` runs. `Idle` runs after `Outer` and is the control.
//! - `--scene app`: an `App` with no plugins. `App::update` runs `Main`, whose
//!   `Main::run_main` runs `First` to `Last`. The ticks are spent in
//!   `RunFixedMainLoop`, so both checks are made by `Update` while `Main` runs.
//!   `First`, `PreUpdate`, `PostUpdate` and `Last` are the controls.
//!
//! The check only visits the schedules stored in `Schedules`, and a running
//! schedule has been taken out of it. A probe passed over by both checks has
//! wrapped: it sees nothing. The exit code is 0 when every probe saw
//! everything, 1 when one did not, 2 when the scene did not go as planned.

use std::process::ExitCode;

use bevy::{
    app::RunFixedMainLoop,
    ecs::{
        change_detection::{CHECK_TICK_THRESHOLD, CheckChangeTicks},
        schedule::ScheduleLabel,
        system::SystemParam,
    },
    prelude::*,
};

const ENTITIES: usize = 3;
const CHECKS: usize = 2;

const HELP: &str = "\
usage: repro-<variant> [--scene world|app]

  --scene world   a plain World: Outer runs Nested, Idle is the control (default)
  --scene app     an App with no plugins: Main runs First to Last

exit code: 0 every probe saw what was created before its first run
           1 a probe saw nothing (the bug)
           2 the scene did not go as planned";

#[derive(Component)]
struct Marker;

#[derive(Resource)]
struct Settings;

/// Makes [`spend_ticks`] spend [`CHECK_TICK_THRESHOLD`] ticks on its next run.
#[derive(Resource, Default)]
struct SpendTicks(bool);

/// The probes' run condition.
#[derive(Resource, Default)]
struct Enabled(bool);

#[derive(Resource, Default)]
struct Report {
    checks: Vec<Check>,
    probes: Vec<Probe>,
}

/// One run of `World::check_change_ticks` that was due.
struct Check {
    tick: u32,
    /// The schedules that were not in `Schedules` then.
    running: Vec<String>,
}

/// What a probe saw at its first run.
struct Probe {
    schedule: &'static str,
    added: usize,
    changed: usize,
    resource_changed: bool,
}

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Outer;

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Nested;

#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct Idle;

/// Stands in for the frames between two checks, which spend this many ticks
/// one system run at a time.
fn spend_ticks(world: &mut World) {
    if std::mem::take(&mut world.resource_mut::<SpendTicks>().0) {
        for _ in 0..CHECK_TICK_THRESHOLD {
            world.increment_change_tick();
        }
    }
}

fn run_nested(world: &mut World) {
    world.run_schedule(Nested);
}

fn enabled(enabled: Res<Enabled>) -> bool {
    enabled.0
}

/// What a probe looks at.
#[derive(SystemParam)]
struct Created<'w, 's> {
    added: Query<'w, 's, (), Added<Marker>>,
    changed: Query<'w, 's, (), Changed<Marker>>,
    settings: Res<'w, Settings>,
}

fn probe(schedule: &'static str) -> impl FnMut(Created, ResMut<Report>) {
    move |created, mut report| {
        report.probes.push(Probe {
            schedule,
            added: created.added.iter().count(),
            changed: created.changed.iter().count(),
            resource_changed: created.settings.is_changed(),
        });
    }
}

fn record_check(
    check: On<CheckChangeTicks>,
    schedules: Res<Schedules>,
    mut report: ResMut<Report>,
) {
    let mut running: Vec<String> = schedules
        .get_temporarily_removed()
        .iter()
        .map(|label| format!("{label:?}"))
        .collect();
    running.sort();
    report.checks.push(Check {
        tick: check.present_tick().get(),
        running,
    });
}

enum Scene {
    World(Box<World>),
    App(Box<App>),
}

impl Scene {
    fn world() -> Self {
        let mut world = World::new();
        populate(&mut world);

        let mut outer = Schedule::new(Outer);
        outer.add_systems((
            (spend_ticks, run_nested).chain(),
            probe("Outer").run_if(enabled),
        ));
        world.add_schedule(outer);

        let mut nested = Schedule::new(Nested);
        nested.add_systems(probe("Nested").run_if(enabled));
        world.add_schedule(nested);

        let mut idle = Schedule::new(Idle);
        idle.add_systems(probe("Idle").run_if(enabled));
        world.add_schedule(idle);

        Self::World(Box::new(world))
    }

    fn app() -> Self {
        let mut app = App::new();
        populate(app.world_mut());

        // `Main::run_main` runs `RunFixedMainLoop` just before `Update`.
        app.add_systems(RunFixedMainLoop, spend_ticks)
            .add_systems(Main, probe("Main").run_if(enabled))
            .add_systems(First, probe("First").run_if(enabled))
            .add_systems(PreUpdate, probe("PreUpdate").run_if(enabled))
            .add_systems(Update, probe("Update").run_if(enabled))
            .add_systems(PostUpdate, probe("PostUpdate").run_if(enabled))
            .add_systems(Last, probe("Last").run_if(enabled));

        Self::App(Box::new(app))
    }

    fn world_mut(&mut self) -> &mut World {
        match self {
            Self::World(world) => world,
            Self::App(app) => app.world_mut(),
        }
    }

    fn frame(&mut self) {
        match self {
            Self::World(world) => {
                world.run_schedule(Outer);
                world.run_schedule(Idle);
            }
            Self::App(app) => app.update(),
        }
    }
}

fn populate(world: &mut World) {
    world.init_resource::<SpendTicks>();
    world.init_resource::<Enabled>();
    world.init_resource::<Report>();
    world.insert_resource(Settings);
    for _ in 0..ENTITIES {
        world.spawn(Marker);
    }
    world.add_observer(record_check);
}

pub fn run(variant: &str) -> ExitCode {
    let mut scene_name = String::from("world");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--scene", Some(name)) if name == "world" || name == "app" => scene_name = name,
            ("--help" | "-h", _) => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("{HELP}");
                return ExitCode::from(2);
            }
        }
    }
    let mut scene = match scene_name.as_str() {
        "app" => Scene::app(),
        _ => Scene::world(),
    };

    println!(
        "{variant}, scene {scene_name}: {ENTITIES} entities and a resource created at tick 1, \
         a check is due every {CHECK_TICK_THRESHOLD} ticks"
    );

    scene.frame();
    println!("frame 1: every system initialized, no probe has run");

    for frame in 2..2 + CHECKS {
        let seen = scene.world_mut().resource::<Report>().checks.len();
        scene.world_mut().resource_mut::<SpendTicks>().0 = true;
        scene.frame();
        for check in &scene.world_mut().resource::<Report>().checks[seen..] {
            println!(
                "frame {frame}: check at tick {}, made while running: {}",
                check.tick,
                check.running.join(", ")
            );
        }
    }

    scene.world_mut().resource_mut::<Enabled>().0 = true;
    scene.frame();
    let frame = 2 + CHECKS;
    let tick = scene.world_mut().change_tick().get();
    println!("frame {frame}: the probes run for the first time, tick {tick}");

    let report = scene.world_mut().resource::<Report>();
    if report.checks.len() != CHECKS || report.probes.is_empty() {
        println!(
            "{variant}: INVALID, {} checks and {} probe runs",
            report.checks.len(),
            report.probes.len()
        );
        return ExitCode::from(2);
    }

    let mut wrong = 0;
    for probe in &report.probes {
        let running = report
            .checks
            .iter()
            .filter(|check| check.running.iter().any(|name| name == probe.schedule))
            .count();
        let ok = probe.added == ENTITIES && probe.changed == ENTITIES && probe.resource_changed;
        if !ok {
            wrong += 1;
        }
        println!(
            "  {:<10} running at {running} of {CHECKS} checks   Added {} of {ENTITIES}   \
             Changed {} of {ENTITIES}   Res::is_changed {:<5}   {}",
            probe.schedule,
            probe.added,
            probe.changed,
            probe.resource_changed,
            if ok { "ok" } else { "WRONG" }
        );
    }

    let probes = report.probes.len();
    if wrong == 0 {
        println!(
            "{variant}: PASS, all {probes} probes saw what was created before their first run"
        );
        ExitCode::SUCCESS
    } else {
        println!(
            "{variant}: FAIL, {wrong} of {probes} probes missed what was created before their first run"
        );
        ExitCode::FAILURE
    }
}
