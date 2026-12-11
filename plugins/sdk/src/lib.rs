//! Minimal WASM guest SDK for sietch shipped and third-party plugins.
//!
//! Every plugin compiles to `wasm32-unknown-unknown`, exports `sietch_alloc`
//! and `sietch_call`, and reaches the outside world strictly through the
//! host-mediated `sietch::host_call` import (enforced by capability grants).

use std::collections::BTreeMap;

pub use base64::Engine as _;
pub use sietch_plugin::{
    HostCall, HostReply, HttpMethod, PluginCall, PluginReply, StorageListEntry,
};

#[link(wasm_import_module = "sietch")]
unsafe extern "C" {
    fn host_call(ptr: i32, len: i32) -> u64;
}

/// Allocates a buffer in guest linear memory for the host to write into.
#[unsafe(no_mangle)]
pub extern "C" fn sietch_alloc(len: i32) -> i32 {
    let cap = usize::try_from(len).unwrap_or(0);
    let mut buf = Vec::<u8>::with_capacity(cap);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr as i32
}

/// Packs `(ptr, len)` into a `u64` returned across the WASM boundary.
pub fn return_bytes(bytes: Vec<u8>) -> u64 {
    let len = bytes.len() as u64;
    let ptr = bytes.as_ptr() as u32 as u64;
    std::mem::forget(bytes);
    (ptr << 32) | len
}

/// Reads bytes from guest memory passed by the host.
///
/// # Safety
/// Must only be called with a valid `(ptr, len)` allocated by `sietch_alloc`.
pub unsafe fn read_input(ptr: i32, len: i32) -> Vec<u8> {
    let slice = unsafe {
        std::slice::from_raw_parts(ptr as u32 as *const u8, usize::try_from(len).unwrap_or(0))
    };
    slice.to_vec()
}

/// Sends a capability-checked call to the host and decodes its reply.
pub fn call_host(call: &HostCall) -> Result<HostReply, String> {
    let bytes = serde_json::to_vec(call).map_err(|e| e.to_string())?;
    let packed = unsafe { host_call(bytes.as_ptr() as i32, bytes.len() as i32) };
    let out_ptr = (packed >> 32) as u32 as usize;
    let out_len = (packed & 0xffff_ffff) as u32 as usize;
    let reply_bytes = unsafe { std::slice::from_raw_parts(out_ptr as *const u8, out_len) };
    let reply: HostReply = serde_json::from_slice(reply_bytes).map_err(|e| e.to_string())?;
    match reply {
        HostReply::Error { message } => Err(message),
        other => Ok(other),
    }
}

pub fn http(
    method: HttpMethod,
    url: &str,
    headers: BTreeMap<String, String>,
    body: Option<&[u8]>,
) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    let body_b64 = body.map(|b| base64::engine::general_purpose::STANDARD.encode(b));
    match call_host(&HostCall::Http {
        method,
        url: url.to_owned(),
        headers,
        body_b64,
        body_from_blob: false,
        response_to_blob: false,
    })? {
        HostReply::Http {
            code,
            headers,
            body_b64,
            ..
        } => {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(&body_b64)
                .map_err(|e| format!("invalid base64 from host: {e}"))?;
            Ok((code, headers, decoded))
        }
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

/// Uploads the host's staged `StorageWrite` binary payload directly without
/// base64-encoding or copying the bytes through WASM linear memory.
pub fn http_upload_blob(
    method: HttpMethod,
    url: &str,
    headers: BTreeMap<String, String>,
) -> Result<(u16, BTreeMap<String, String>, Vec<u8>), String> {
    match call_host(&HostCall::Http {
        method,
        url: url.to_owned(),
        headers,
        body_b64: None,
        body_from_blob: true,
        response_to_blob: false,
    })? {
        HostReply::Http {
            code,
            headers,
            body_b64,
            ..
        } => {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(&body_b64)
                .map_err(|e| format!("invalid base64 from host: {e}"))?;
            Ok((code, headers, decoded))
        }
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

/// Downloads an HTTP response body directly into the host's `StorageRead`
/// binary buffer without copying large pack payloads into WASM linear memory.
pub fn http_download_blob(
    method: HttpMethod,
    url: &str,
    headers: BTreeMap<String, String>,
) -> Result<(u16, BTreeMap<String, String>, usize), String> {
    match call_host(&HostCall::Http {
        method,
        url: url.to_owned(),
        headers,
        body_b64: None,
        body_from_blob: false,
        response_to_blob: true,
    })? {
        HostReply::Http {
            code,
            headers,
            body_len,
            ..
        } => Ok((code, headers, body_len)),
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

pub fn kv_get(key: &str) -> Result<Option<String>, String> {
    match call_host(&HostCall::KvGet {
        key: key.to_owned(),
    })? {
        HostReply::Kv { value } => Ok(value),
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

pub fn kv_set(key: &str, value: &str) -> Result<(), String> {
    match call_host(&HostCall::KvSet {
        key: key.to_owned(),
        value: value.to_owned(),
    })? {
        HostReply::Ok => Ok(()),
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

pub fn command(
    program: &str,
    args: &[&str],
    env: BTreeMap<String, String>,
) -> Result<(Option<i32>, String, String), String> {
    match call_host(&HostCall::Command {
        program: program.to_owned(),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
        env,
    })? {
        HostReply::Command {
            exit_code,
            stdout,
            stderr,
        } => Ok((exit_code, stdout, stderr)),
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

pub fn secret(reference: &str) -> Result<String, String> {
    match call_host(&HostCall::Secret {
        reference: reference.to_owned(),
    })? {
        HostReply::Secret { value } => Ok(value),
        other => Err(format!("unexpected host reply: {other:?}")),
    }
}

pub fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| format!("invalid base64: {e}"))
}

/// Dispatches an incoming `sietch_call` pointer/length pair to `handler`.
pub fn dispatch(ptr: i32, len: i32, handler: impl FnOnce(PluginCall) -> PluginReply) -> u64 {
    let input = unsafe { read_input(ptr, len) };
    let reply = match serde_json::from_slice::<PluginCall>(&input) {
        Ok(call) => handler(call),
        Err(err) => PluginReply::Error {
            message: format!("invalid plugin call: {err}"),
            not_found: false,
        },
    };
    let bytes = serde_json::to_vec(&reply).unwrap_or_else(|_| {
        br#"{"result":"error","message":"failed to encode plugin reply"}"#.to_vec()
    });
    return_bytes(bytes)
}
