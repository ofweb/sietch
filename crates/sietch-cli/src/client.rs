//! Talking to the daemon.

use er::*;
use sietch_daemon::{Client, ClientError};
use sietch_proto::{Event, Failure, Request, Response};

use crate::{CliError, Env};

/// A failure from the daemon, with its causes, as the CLI reports errors.
pub fn failure(failure: Failure) -> ErTree<CliError> {
    let mut causes = failure.causes.into_iter().rev();
    let Some(innermost) = causes.next() else {
        return er_new!(CliError::new(failure.message));
    };
    let mut err = er_new!(CliError::new(innermost));
    for cause in causes {
        err = err.er(|_| cause);
    }
    err.er(|_| failure.message)
}

/// Sends `request` to the daemon and returns its answer, passing every
/// event before it to `on_event`.
pub fn ask(
    env: &Env,
    request: Request,
    on_event: impl FnMut(Event),
) -> ErResult<Response, CliError> {
    Client::new(&env.paths.socket)
        .request(request, on_event)
        .map_err(|err| match err {
            ClientError::Failed(failed) => failure(failed),
            ClientError::NotRunning { ref socket } => er_new!(CliError::new(format!(
                "{err} (no daemon at {})",
                crate::files::display(socket, &env.home)
            ))),
            other => er_new!(CliError::new(other.to_string())),
        })
}

/// Sends a request that answers with no events.
pub fn answer(env: &Env, request: Request) -> ErResult<Response, CliError> {
    ask(env, request, |_| {})
}

/// The daemon answered something other than what a command expects.
pub fn unexpected(response: &Response) -> ErTree<CliError> {
    er_new!(CliError::new(format!(
        "the daemon answered something unexpected: {response:?}"
    )))
}
