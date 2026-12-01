//! Navo's app: start-up, services and the window; `run` is the whole program.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line entry point reports to the terminal"
)]

mod app_menu;
#[cfg(feature = "tester")]
mod bench;
mod button_bar;
mod cli;
mod clip_module;
mod clipboard;
pub mod compare;
mod console;
mod contrast;
mod crash;
mod crash_report;
mod diag;
mod drag;
mod drives;
mod editor;
pub mod editor_tools;
mod files;
mod git;
mod gui;
#[cfg(feature = "tester")]
mod heap;
#[cfg(feature = "tester")]
mod index_memory;
mod index_service;
mod installer;
mod instance;
mod instance_start;
mod jobs;
mod keymap;
mod launch;
mod logging;
mod lsp;
mod metrics;
mod migration;
mod pdf_helper;
#[cfg(feature = "tester")]
mod perf;
mod profile;
mod rename_hooks;
mod rename_log;
mod resident;
mod retained_hooks;
mod search_hooks;
#[cfg(any(windows, test))]
mod service_version_step;
mod settings;
mod shell_menu;
pub mod splash;
mod startup;
mod terminal;
mod updater;
mod user_commands;
mod virtual_paste;
mod watch_file;

use std::ops::ControlFlow;
#[cfg(feature = "tester")]
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use cli::{Command, Start};
use instance_start::prepare_instance;
use metrics::ProcessClock;
use navo_core::Location;
use navo_store::StoreDirs;
use navo_ui::window_view::{OpenSender, open_requests};
use profile::Profile;

/// Runs Navo with the process arguments and returns its exit code.
pub fn run() -> ExitCode {
    installer::run();
    #[cfg(feature = "tester")]
    heap::install();
    let result = execute(std::env::args_os().skip(1), StoreDirs::detect);
    logging::shutdown();
    result
}

fn execute(
    args: impl IntoIterator<Item = std::ffi::OsString>,
    detect: impl FnOnce() -> Option<StoreDirs>,
) -> ExitCode {
    let started = Instant::now();
    metrics::mark("main");
    let args: Vec<std::ffi::OsString> = args.into_iter().collect();
    let parsed = cli::parse(args.iter().cloned());
    if parsed.as_ref().map_or(true, Command::uses_console) {
        console::attach();
    }
    let command = match parsed {
        Ok(Command::PdfHelper) => return pdf_helper::run(),
        Ok(Command::CrashServer { socket, logs }) => return crash::serve(&socket, &logs),
        Ok(Command::IndexService(action)) => return index_service::run(action),
        #[cfg(feature = "tester")]
        Ok(Command::Bench(options)) => return bench::run(&options),
        #[cfg(feature = "tester")]
        Ok(Command::BenchIndex { json }) => return bench::index::run(json),
        #[cfg(feature = "tester")]
        Ok(Command::IndexMemory) => return index_memory::run(),
        Ok(command) => command,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    let opening = match &command {
        Command::Open(start) => match gui::pane_folders(start) {
            Ok(panes) => {
                updater::apply::at_start(&command, &args);
                Opening { panes }
            }
            Err(message) => {
                console::attach();
                eprintln!("navo: {message}\n{}", cli::USAGE);
                return ExitCode::from(2);
            }
        },
        _ => Opening {
            panes: [None, None],
        },
    };
    execute_command(command, opening, started, detect)
}

struct Opening {
    panes: [Option<Location>; 2],
}

fn execute_command(
    command: Command,
    opening: Opening,
    started: Instant,
    detect: impl FnOnce() -> Option<StoreDirs>,
) -> ExitCode {
    let clock = ProcessClock::detect(started, metrics::process_age);
    let profile = match &command {
        Command::Open(start) => profile::choose(start, detect),
        Command::CrashTest(root) => Ok(Profile::Folder(StoreDirs::in_profile(root))),
        _ => Ok(Profile::User(detect())),
    };
    let profile = match profile {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("navo: cannot create a temporary profile for --metrics: {error}");
            return ExitCode::FAILURE;
        }
    };
    match command {
        Command::Open(start) => open_window(start, (opening, clock), &profile, gui::open),
        Command::Version => {
            let _diagnostics = install_logging(&profile);
            println!("navo {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        #[cfg(feature = "tester")]
        Command::UpdateStatus => {
            let _diagnostics = install_logging(&profile);
            println!("{}", updater::test_feed::status());
            ExitCode::SUCCESS
        }
        #[cfg(feature = "tester")]
        Command::DiagReport(path) => write_report(&path, started, &profile),
        Command::CrashTest(_) => crash_test(&profile),
        Command::PdfHelper => pdf_helper::run(),
        Command::CrashServer { socket, logs } => crash::serve(&socket, &logs),
        Command::IndexService(action) => index_service::run(action),
        #[cfg(feature = "tester")]
        Command::Bench(options) => bench::run(&options),
        #[cfg(feature = "tester")]
        Command::BenchIndex { json } => bench::index::run(json),
        #[cfg(feature = "tester")]
        Command::IndexMemory => index_memory::run(),
    }
}

/// The CI crash probe: `NAVO_CRASH_TEST=1` panics, `native` raises an access violation once the
/// native reporter attached. On Windows both exit 3 without it. Any other value exits 2 and
/// writes nothing.
#[inline(never)]
#[allow(clippy::panic, reason = "an opt-in CI probe exercises the panic hook")]
fn crash_test(profile: &Profile) -> ExitCode {
    let native = match std::env::var_os("NAVO_CRASH_TEST")
        .as_deref()
        .and_then(|v| v.to_str())
    {
        Some("1") => false,
        Some("native") => true,
        _ => {
            eprintln!("navo: --crash-test requires NAVO_CRASH_TEST=1 or native");
            return ExitCode::from(2);
        }
    };
    let diagnostics = install_logging(profile);
    crash::install(profile.dirs().map(|dirs| dirs.data.as_path()), &diagnostics);
    // Both probes wait, so a failed attach fails the probe instead of looking like a crash.
    #[cfg(windows)]
    if !crash::ready(crash::ATTACH_BUDGET) {
        eprintln!("navo: native crash reporter did not attach");
        return ExitCode::from(3);
    }
    if native {
        crash::raise_access_violation();
    }
    tracing::warn!("crash test about to panic");
    panic!("Navo CI crash test");
}

fn install_logging(profile: &Profile) -> logging::Diagnostics {
    let diagnostics = logging::install(profile.dirs().map(|dirs| dirs.data.as_path()));
    logging::log_start();
    metrics::mark("logging ready");
    diagnostics
}

#[cfg(feature = "tester")]
fn write_report(path: &Path, started: Instant, profile: &Profile) -> ExitCode {
    let diagnostics = install_logging(profile);
    let data = profile.dirs().map(|dirs| dirs.data.as_path());
    match diag::write_on_demand(path, started, &diagnostics, data) {
        Ok(summary) => {
            println!("navo: wrote {} ({} bytes)", path.display(), summary.bytes);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("navo: cannot write {}: {error}", path.display());
            ExitCode::FAILURE
        }
    }
}

fn open_window(
    start: Start,
    opening: (Opening, ProcessClock),
    profile: &Profile,
    open: impl FnOnce(gui::Launch),
) -> ExitCode {
    let (Opening { panes }, clock) = opening;
    let (sender, requests) = open_requests();
    let (guard, mut splash) = match prepare_instance(&start, profile, sender.clone()) {
        Ok(ControlFlow::Continue(first)) => first,
        Ok(ControlFlow::Break(code)) => return code,
        Err(error) => {
            console::attach();
            eprintln!("navo: {error}");
            return ExitCode::FAILURE;
        }
    };
    let migrated = match migrate(&start, profile, guard.is_some(), &mut splash) {
        ControlFlow::Continue(report) => report,
        ControlFlow::Break(code) => return code,
    };
    let diagnostics = install_logging(profile);
    start.log_deprecated_flags();
    migrated.iter().for_each(migration::Report::log);
    install_reporters(profile, &diagnostics);
    let (stale_crash, running) = prepare_crash(profile, guard.as_ref());
    let unclean = stale_crash.is_some();
    let pending_crash = filter_upgrade_banner(
        stale_crash,
        installer::restarted(),
        env!("CARGO_PKG_VERSION"),
    );
    let store = check_store(profile, unclean, &start);
    let (run, trace) = match instrumentation(&start, clock) {
        Ok(started) => started,
        Err(code) => return code,
    };
    let running_fallback = running.clone();
    let _active_running = running.as_ref().map(crash::register_active);
    let inputs = LaunchInputs {
        trace,
        panes,
        splash,
        requests,
        resident: guard.is_some().then_some(sender),
        running,
        store,
        crash: crash_report::CrashStart {
            pending: pending_crash,
            started: Instant::now(),
            diagnostics,
            recovery: None,
        },
    };
    open(launch(start, profile, run.as_ref(), inputs));
    if let Some(running) = &running_fallback
        && let Err(error) = running.finish()
    {
        tracing::warn!(%error, "cannot remove the running marker after exit");
    }
    if let Err(error) = profile.cleanup().run() {
        eprintln!("navo: cannot remove the temporary profile: {error}");
        return ExitCode::FAILURE;
    }
    run.map_or(ExitCode::SUCCESS, |run| run.exit_code())
}

struct LaunchInputs {
    trace: Option<navo_ui::window_view::InputTrace>,
    panes: [Option<Location>; 2],
    splash: splash::Splash,
    requests: navo_ui::window_view::OpenInbox,
    resident: Option<OpenSender>,
    running: Option<std::sync::Arc<crash::Running>>,
    store: crash::store::StoreStart,
    crash: crash_report::CrashStart,
}

fn launch(
    start: Start,
    profile: &Profile,
    run: Option<&metrics::Run>,
    inputs: LaunchInputs,
) -> gui::Launch {
    gui::Launch {
        trace: inputs.trace,
        experimental_retention: start.retention,
        path: start.path,
        view: start.view,
        panes: inputs.panes,
        splash: inputs.splash,
        dirs: profile.dirs().cloned(),
        cleanup: profile.cleanup(),
        start_watch: run.map(metrics::Run::watch),
        instance_requests: inputs.requests,
        resident: inputs.resident,
        running: inputs.running,
        store: inputs.store,
        crash: inputs.crash,
    }
}

fn instrumentation(
    start: &Start,
    clock: ProcessClock,
) -> Result<
    (
        Option<metrics::Run>,
        Option<navo_ui::window_view::InputTrace>,
    ),
    ExitCode,
> {
    let trace = start
        .trace
        .clone()
        .map(navo_ui::window_view::InputTrace::new)
        .transpose()
        .map_err(|error| {
            console::attach();
            eprintln!("navo: cannot start input tracing: {error}");
            ExitCode::FAILURE
        })?;
    let run = start
        .metrics
        .clone()
        .map(|path| metrics::Run::new(path, clock));
    Ok((run, trace))
}

fn install_reporters(profile: &Profile, diagnostics: &logging::Diagnostics) {
    let data = profile.dirs().map(|dirs| dirs.data.as_path());
    crash::install(data, diagnostics);
    #[cfg(feature = "tester")]
    perf::install(Instant::now(), diagnostics, data);
}

fn check_store(profile: &Profile, unclean: bool, start: &Start) -> crash::store::StoreStart {
    crash::store::check_store(
        profile.dirs().map(|dirs| dirs.data.as_path()),
        unclean,
        start.retention,
    )
}

fn migrates(start: &Start, profile: &Profile, guarded: bool) -> bool {
    !start.is_metrics() && (guarded || matches!(profile, Profile::User(Some(_))))
}

fn migrate(
    start: &Start,
    profile: &Profile,
    guarded: bool,
    splash: &mut splash::Splash,
) -> ControlFlow<ExitCode, Option<migration::Report>> {
    if !migrates(start, profile, guarded) {
        return ControlFlow::Continue(None);
    }
    let report = migration::start(profile, &mut migration::Dialogs { splash });
    if matches!(report.settled, migration::Settled::Quit) {
        return ControlFlow::Break(ExitCode::FAILURE);
    }
    ControlFlow::Continue(Some(report))
}

fn filter_upgrade_banner(
    pending: Option<crash::Pending>,
    restarted: bool,
    current_version: &str,
) -> Option<crash::Pending> {
    let pending = pending?;
    if pending.is_upgrade_transition(restarted, current_version) {
        tracing::info!(
            previous = pending.version().unwrap_or("unknown"),
            current = current_version,
            restarted,
            "skipping unexpected-close banner after version upgrade"
        );
        return None;
    }
    Some(pending)
}

fn prepare_crash(
    profile: &Profile,
    guard: Option<&instance::Guard>,
) -> (
    Option<crash::Pending>,
    Option<std::sync::Arc<crash::Running>>,
) {
    if guard.is_none() {
        return (None, None);
    }
    let Some(dirs) = profile.dirs() else {
        return (None, None);
    };
    remove_orphan_temps(dirs);
    let pending = crash::pending(&dirs.data);
    let running = match crash::Running::start(&dirs.data) {
        Ok(running) => Some(std::sync::Arc::new(running)),
        Err(error) => {
            tracing::warn!(%error, "cannot create the running marker");
            None
        }
    };
    (pending, running)
}

fn remove_orphan_temps(dirs: &StoreDirs) {
    match dirs.remove_orphan_temps() {
        Ok(0) => {}
        Ok(count) => tracing::info!(count, "removed temp files left by interrupted saves"),
        Err(error) => {
            tracing::warn!(%error, "cannot look for temp files left by interrupted saves")
        }
    }
}

#[cfg(test)]
mod tests;
