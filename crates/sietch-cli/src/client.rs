//! Talking to the daemon.

use exn::Exn;
use sietch_daemon::{Client, ClientError};
use sietch_proto::{Event, Failure, Request, Response};

use crate::{CliError, Env};

/// A failure from the daemon, with its causes, as the CLI reports errors.
pub fn exn(failure: Failure) -> Exn<CliError> {
    let mut causes = failure.causes.into_iter().rev();
    let Some(innermost) = causes.next() else {
        return Exn::new(CliError::new(failure.message));
    };
    let mut err = Exn::new(CliError::new(innermost));
    for cause in causes {
        err = err.raise(CliError::new(cause));
    }
    err.raise(CliError::new(failure.message))
}

/// Sends `request` to the daemon and returns its answer, passing every
/// event before it to `on_event`.
pub fn ask(
    env: &Env,
    request: Request,
    on_event: impl FnMut(Event),
) -> Result<Response, Exn<CliError>> {
    Client::new(&env.paths.socket)
        .request(request, on_event)
        .map_err(|err| match err {
            ClientError::Failed(failure) => exn(failure),
            ClientError::NotRunning { ref socket } => Exn::new(CliError::new(format!(
                "{err} (no daemon at {})",
                crate::files::display(socket, &env.home)
            ))),
            other => Exn::new(CliError::new(other.to_string())),
        })
}

/// Sends a request that answers with no events.
pub fn answer(env: &Env, request: Request) -> Result<Response, Exn<CliError>> {
    ask(env, request, |_| {})
}

/// The daemon answered something other than what a command expects.
pub fn unexpected(response: &Response) -> Exn<CliError> {
    Exn::new(CliError::new(format!(
        "the daemon answered something unexpected: {response:?}"
    )))
}
