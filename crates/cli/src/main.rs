use clap::{Parser, Subcommand};
use kapture_core::doctor::{self, CheckStatus, DoctorReport};
use std::process::ExitCode;

#[derive(Parser, Debug)]
#[command(name = "kapture", version, about = "KDE desktop snapshot tool")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check Plasma version, required commands, and login manager availability.
    Doctor,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Doctor => run_doctor(),
    }
}

fn run_doctor() -> ExitCode {
    let report = doctor::run_doctor();
    print_report(&report);

    if report.is_ready() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn print_report(report: &DoctorReport) {
    println!("kapture doctor");
    println!();

    let mut ok_count = 0usize;
    let mut warning_count = 0usize;
    let mut missing_count = 0usize;

    for check in &report.checks {
        let marker = match check.status {
            CheckStatus::Ok => {
                ok_count += 1;
                "[ok]"
            }
            CheckStatus::Warning => {
                warning_count += 1;
                "[warn]"
            }
            CheckStatus::Missing => {
                missing_count += 1;
                "[miss]"
            }
        };

        println!("{marker:<7} {:<34} {}", check.name, check.details);
    }

    println!();
    println!("Summary: {ok_count} ok, {warning_count} warning(s), {missing_count} missing");

    if report.is_ready() {
        println!("Status: ready for basic kapture workflows.");
    } else {
        println!("Status: missing required dependencies; install/fix missing items before using kapture.");
    }
}
