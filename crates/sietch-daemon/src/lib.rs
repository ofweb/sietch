//! The daemon: one core that owns the queue, the schedules and `local.db`,
//! the socket clients reach it through, and the worker processes that do
//! the jobs.

mod access;
mod config;
mod core;
mod device;
pub mod doctor;
mod history;
mod host;
pub mod onboarding;
mod ops;
mod paths;
pub mod plugins_ops;
mod receiving;
mod records;
mod runner;
pub mod secrets_ops;
mod server;
mod service;
mod settings;
mod web;
mod work;
mod worker;

pub use config::{load, read_sources, write_atomic};
pub use core::{Core, CoreMsg, CoreSender, Replier};
pub use device::{KEY_FILE, device_id, device_key};
pub use host::{Host, SystemHost, TestHost};
pub use paths::{PathSetup, Paths};
pub use records::{RecordsCache, RecordsPass, RecordsReport};
pub use runner::{ProcessRunner, Runner, WorkOrder};
pub use server::{Client, ClientError};
pub use service::run;
pub use work::{SHARED_DB, WorkerInput, WorkerOutput, execute, open_shared};
pub use worker::main as worker_main;

use sietch_proto::Failure;

/// A failure from an error and its sources.
pub fn failure(message: impl Into<String>, err: &dyn std::error::Error) -> Failure {
    let mut causes = vec![err.to_string()];
    let mut source = err.source();
    while let Some(cause) = source {
        causes.push(cause.to_string());
        source = cause.source();
    }
    Failure {
        message: message.into(),
        causes,
    }
}
