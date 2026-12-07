//! `sietch worker`: the process the daemon runs one job in.

use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sietch_proto::{Failure, ProgressView};
use sietch_repo::Progress;

use crate::work::{WorkerInput, WorkerOutput, execute};

fn emit(output: &WorkerOutput) {
    let Ok(line) = serde_json::to_string(output) else {
        return;
    };
    let mut stdout = std::io::stdout().lock();
    // The daemon is gone: nobody wants the result, so stop at once.
    if writeln!(stdout, "{line}")
        .and_then(|()| stdout.flush())
        .is_err()
    {
        std::process::exit(2);
    }
}

/// Reads the job from stdin, does it, and prints progress and the result on
/// stdout. Exits when stdin closes, which is how the daemon stops it and
/// how a worker notices the daemon has died.
pub fn main() -> ExitCode {
    let mut line = String::new();
    let mut stdin = std::io::stdin().lock();
    if stdin.read_line(&mut line).is_err() {
        return ExitCode::FAILURE;
    }
    let input: WorkerInput = match serde_json::from_str(&line) {
        Ok(input) => input,
        Err(err) => {
            emit(&WorkerOutput::Failed(Failure::new(format!(
                "the worker can't read its job: {err}"
            ))));
            return ExitCode::FAILURE;
        }
    };
    drop(stdin);
    std::thread::spawn(|| {
        let mut rest = Vec::new();
        let _ = std::io::stdin().lock().read_until(0, &mut rest);
        std::process::exit(3);
    });

    // Tests slow reading down to keep a backup running long enough to cancel
    // or kill it.
    let progress = Arc::new(
        match std::env::var("SIETCH_TEST_READ_LIMIT")
            .ok()
            .and_then(|limit| limit.parse().ok())
        {
            Some(bytes_per_second) => Progress::limited(bytes_per_second),
            None => Progress::default(),
        },
    );
    let done = Arc::new(AtomicBool::new(false));
    let reporter = {
        let progress = Arc::clone(&progress);
        let done = Arc::clone(&done);
        std::thread::spawn(move || {
            let mut last = ProgressView::default();
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                let now = ProgressView {
                    files_read: progress.files_read(),
                    bytes_read: progress.bytes_read(),
                    current: progress.current(),
                };
                if now != last && !done.load(Ordering::Relaxed) {
                    emit(&WorkerOutput::Progress(now.clone()));
                    last = now;
                }
            }
        })
    };
    let result = execute(&input, &progress);
    drop(input);
    done.store(true, Ordering::Relaxed);
    let _ = reporter.join();
    match result {
        Ok(result) => {
            emit(&WorkerOutput::Done(Box::new(result)));
            ExitCode::SUCCESS
        }
        Err(failure) => {
            emit(&WorkerOutput::Failed(failure));
            ExitCode::FAILURE
        }
    }
}
