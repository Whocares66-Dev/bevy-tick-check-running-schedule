#[path = "../../shared/repro.rs"]
mod repro;

fn main() -> std::process::ExitCode {
    repro::run("baseline")
}
