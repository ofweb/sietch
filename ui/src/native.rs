use super::*;
use sietch_proto::{Envelope, PROTOCOL, Reply, Response};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

fn socket() -> Result<PathBuf, String> {
    let path = |key| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    path("XDG_RUNTIME_DIR")
        .map(|p| p.join("sietch"))
        .or_else(|| path("SIETCH_HOME"))
        .or_else(|| path("XDG_DATA_HOME").map(|p| p.join("sietch")))
        .or_else(|| path("HOME").map(|p| p.join(".local/share/sietch")))
        .map(|p| p.join("sietch.sock"))
        .ok_or_else(|| "Cannot locate the daemon socket".into())
}

fn ask(request: Request) -> Result<Response, String> {
    let stream = UnixStream::connect(socket()?).map_err(|e| format!("Cannot reach sietch. {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    exchange(stream, request)
}

fn exchange(mut stream: UnixStream, request: Request) -> Result<Response, String> {
    let envelope = Envelope {
        protocol: PROTOCOL,
        request,
    };
    writeln!(stream, "{}", serde_json::to_string(&envelope).unwrap()).map_err(|e| e.to_string())?;
    for line in BufReader::new(stream).lines() {
        let line = line.map_err(|e| e.to_string())?;
        match serde_json::from_str::<Reply>(&line).map_err(|e| e.to_string())? {
            Reply::Done(result) => return Ok(*result),
            Reply::Error(error) => return Err(error.one_line()),
            Reply::Event(_) => {}
        }
    }
    Err("Daemon closed the connection".into())
}

pub fn launch() -> Result<(), String> {
    let (sender, receiver) = mpsc::channel();
    let mut state = State {
        sender: Some(sender),
        ..Default::default()
    };
    state.navigate(0);
    let app = rune::AppSpec::without_init("sietch", (1080., 760.), view).with_state(state);
    let handle = app.handle();
    std::thread::spawn(move || {
        loop {
            match receiver.recv_timeout(Duration::from_secs(5)) {
                Ok(request) => {
                    let result = ask(request);
                    handle.update(move |s, _| s.receive(result));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => handle.update(|s, _| s.live()),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    app.try_run()
}

#[test]
fn socket_round_trip_uses_the_daemon_protocol() {
    let (client, mut server) = UnixStream::pair().unwrap();
    let worker = std::thread::spawn(move || {
        let mut line = String::new();
        BufReader::new(&server).read_line(&mut line).unwrap();
        let envelope: Envelope = serde_json::from_str(&line).unwrap();
        assert_eq!(envelope.protocol, PROTOCOL);
        assert_eq!(envelope.request, Request::Status { device: None });
        let reply = Reply::Done(Box::new(Response::Status(
            serde_json::from_value(preview().data).unwrap(),
        )));
        writeln!(server, "{}", serde_json::to_string(&reply).unwrap()).unwrap();
    });
    let response = exchange(client, Request::Status { device: None }).unwrap();
    worker.join().unwrap();
    assert_eq!(
        response,
        Response::Status(serde_json::from_value(preview().data).unwrap())
    );
}
