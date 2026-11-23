//! `--child-mode <id>`: a **demonstration child**, not a sandboxed renderer.
//!
//! When `gudea-window` is launched with `--child-mode <id>` it does not create
//! a window. Instead it reads **one** length-prefixed [`IpcRequest`] from
//! stdin, renders the HTML in `request.payload` with the same first-party
//! engine the parent uses, hashes the rendered RGBA pixels, and writes one
//! length-prefixed [`IpcResponse`] to stdout.
//!
//! ## Honest scope — read this before trusting it
//!
//! * This is **process launching, not isolation**. The child inherits the
//!   ordinary OS security context: no Job Object, AppContainer, namespace,
//!   seccomp filter, privilege drop, resource limit or sandbox profile is
//!   applied. Nothing here is a "sandboxed renderer".
//! * The child renders whatever source the parent sends. It does not enforce
//!   attestation, site isolation or capability checks itself; those are
//!   parent-side data-model checks performed by `ProcessSupervisor::dispatch`.
//! * IPC frames are unauthenticated. Only the parent-side attestation gate
//!   gives them meaning, and even that is policy data, not OS enforcement.
//! * The pixel hash is a deterministic FNV-1a checksum for demonstration and
//!   parent-side status reporting. It is **not** a cryptographic digest, a
//!   proof of correct rendering, or a trustworthy measurement of an untrusted
//!   child. The parent still renders locally for display.
//! * Exactly one request/response pair is served per invocation; there is no
//!   long-lived message loop and no network or file I/O beyond the HTML source
//!   the parent placed in the request payload.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::process::ExitCode;

use gudea_platform::ipc::{
    decode_frame, encode_response, parse_request, FrameCap, IpcError, IpcRequest, IpcResponse,
    ResponseStatus, IPC_HEADER_LEN,
};

/// Fixed viewport width used for the demonstration render (CSS pixels).
///
/// The child has no window, so there is no live viewport to consult. The
/// parent's local render may use a different width; only the hash is returned.
pub const CHILD_VIEWPORT_WIDTH: u32 = 800;

/// Prefix that marks a payload as one of these demonstration pixel hashes.
pub const HASH_PREFIX: &str = "fnv1a64:";

/// FNV-1a offset basis (64-bit).
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a prime (64-bit).
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Deterministic 64-bit FNV-1a hash of the canvas dimensions and RGBA bytes.
///
/// Dimensions are mixed in first so two canvases with identical pixel bytes
/// but different widths cannot produce the same value. This is a checksum for
/// demonstration, **not** a cryptographic hash.
pub fn pixel_hash(width: usize, height: usize, pixels: &[u8]) -> String {
    let mut hash = FNV_OFFSET;
    for byte in (width as u64)
        .to_le_bytes()
        .iter()
        .chain(&(height as u64).to_le_bytes())
        .chain(pixels.iter())
    {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    let mut out = String::from(HASH_PREFIX);
    let _ = write!(&mut out, "{hash:016x}");
    out
}

/// Whether a payload looks like a hash produced by [`pixel_hash`].
///
/// The navigator does not require this to trust the response for *data*
/// purposes; it is offered for diagnostics and tests.
pub fn is_hash_payload(payload: &str) -> bool {
    payload
        .strip_prefix(HASH_PREFIX)
        .is_some_and(|rest| rest.len() == 16 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Observable outcome of one served child request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildResult {
    /// Correlation id echoed from the request (0 for an unreadable request).
    pub request_id: u64,
    /// Child id supplied on the command line.
    pub child_id: u64,
    /// Status written in the response.
    pub status: ResponseStatus,
    /// Hash payload on success, empty otherwise.
    pub hash: String,
}

impl ChildResult {
    fn from_response(response: &IpcResponse) -> Self {
        Self {
            request_id: response.request_id,
            child_id: response.child_id,
            status: response.status,
            hash: response.payload.clone(),
        }
    }
}

/// Reads exactly one framed request, returning `Err` instead of blocking
/// forever when stdin closes before a complete frame arrives.
fn read_one_request<R: Read>(input: &mut R, cap: FrameCap) -> Result<IpcRequest, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match decode_frame(&buffer, cap) {
            Ok((frame, _)) => {
                return parse_request(&frame)
                    .map_err(|error| format!("child: invalid request: {error}"));
            }
            Err(IpcError::IncompleteFrame) => {}
            Err(error) => return Err(format!("child: invalid frame: {error}")),
        }
        // Guard against an endless, oversized header before a full frame.
        if buffer.len() > cap.max_payload() + IPC_HEADER_LEN {
            return Err("child: request frame exceeds cap".to_string());
        }
        let count = input
            .read(&mut chunk)
            .map_err(|error| format!("child: stdin read failed: {error}"))?;
        if count == 0 {
            return Err("child: stdin closed before a complete request".to_string());
        }
        buffer.extend_from_slice(&chunk[..count]);
    }
}

/// Renders the request payload with the existing engine and builds the reply.
///
/// No window, GPU device or event loop is touched here. Render failures become
/// an `Error` response rather than a crash, so the parent can fall back to its
/// own local render path.
pub fn handle_request(request: &IpcRequest, child_id: u64) -> IpcResponse {
    let response = |status, reason: String, payload: String| IpcResponse {
        request_id: request.request_id,
        child_id,
        status,
        reason,
        payload,
    };
    match gudea_browser::render_html_source(&request.payload, CHILD_VIEWPORT_WIDTH) {
        Ok(page) => response(
            ResponseStatus::Ok,
            String::new(),
            pixel_hash(
                page.canvas.width(),
                page.canvas.height(),
                page.canvas.pixels(),
            ),
        ),
        Err(error) => response(ResponseStatus::Error, error.message(), String::new()),
    }
}

fn write_response<W: Write>(
    output: &mut W,
    response: IpcResponse,
    cap: FrameCap,
) -> Result<ChildResult, String> {
    let result = ChildResult::from_response(&response);
    let wire = encode_response(&response, cap)
        .map_err(|error| format!("child: cannot encode response: {error}"))?;
    output
        .write_all(&wire)
        .map_err(|error| format!("child: stdout write failed: {error}"))?;
    output
        .flush()
        .map_err(|error| format!("child: stdout flush failed: {error}"))?;
    Ok(result)
}

/// Serves one request/response pair over the supplied streams.
///
/// Even a malformed or truncated request gets an `Error` response, so a parent
/// that waits for one frame always receives one. Only a failure to *write* the
/// response is reported as `Err`.
pub fn serve_one_request<R: Read, W: Write>(
    child_id: u64,
    input: &mut R,
    output: &mut W,
    cap: FrameCap,
) -> Result<ChildResult, String> {
    let request = match read_one_request(input, cap) {
        Ok(request) => request,
        Err(reason) => {
            return write_response(
                output,
                IpcResponse {
                    request_id: 0,
                    child_id,
                    status: ResponseStatus::Error,
                    reason,
                    payload: String::new(),
                },
                cap,
            );
        }
    };
    write_response(output, handle_request(&request, child_id), cap)
}

/// Real stdin/stdout entry point used by `gudea-window --child-mode <id>`.
pub fn run_child_mode(child_id: u64) -> ExitCode {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    match serve_one_request(child_id, &mut input, &mut output, FrameCap::MAX) {
        Ok(result) => {
            if result.status != ResponseStatus::Ok {
                eprintln!("child {child_id}: {}", status_note(&result));
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn status_note(result: &ChildResult) -> String {
    match result.status {
        ResponseStatus::Ok => format!("hash {}", result.hash),
        ResponseStatus::Denied => "denied by policy".to_string(),
        ResponseStatus::Error => "render request failed".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gudea_platform::ipc::parse_response;

    fn request(payload: &str) -> IpcRequest {
        IpcRequest {
            request_id: 42,
            child_id: 7,
            process_key: "origin:https://example.com".to_string(),
            operation: "read-dom".to_string(),
            origin: "https://example.com".to_string(),
            token_id: 3,
            payload: payload.to_string(),
        }
    }

    fn cap() -> FrameCap {
        FrameCap::new(8192).unwrap()
    }

    #[test]
    fn pixel_hash_is_deterministic_and_hex_encoded() {
        let pixels = vec![1u8, 2, 3, 4, 5, 6, 7, 8];
        let first = pixel_hash(2, 1, &pixels);
        assert_eq!(first, pixel_hash(2, 1, &pixels));
        assert!(is_hash_payload(&first));
        assert_eq!(first.len(), HASH_PREFIX.len() + 16);
    }

    #[test]
    fn pixel_hash_changes_with_pixel_data_and_dimensions() {
        let a = pixel_hash(1, 1, &[9, 9, 9, 255]);
        let b = pixel_hash(1, 1, &[9, 9, 10, 255]);
        let c = pixel_hash(2, 1, &[9, 9, 9, 255, 9, 9, 9, 255]);
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn hash_payload_recognizes_only_valid_hashes() {
        assert!(is_hash_payload("fnv1a64:0123456789abcdef"));
        assert!(!is_hash_payload("fnv1a64:0123456789abcdeg"));
        assert!(!is_hash_payload("fnv1a64:short"));
        assert!(!is_hash_payload("sha256:0123456789abcdef"));
    }

    #[test]
    fn serving_one_request_echoes_ids_and_returns_a_hash() {
        let req = request("<html><body><h1>Hi</h1></body></html>");
        let wire = gudea_platform::ipc::encode_request(&req, cap()).unwrap();
        let mut input = std::io::Cursor::new(wire);
        let mut output = Vec::new();
        let result = serve_one_request(7, &mut input, &mut output, cap()).unwrap();
        assert_eq!(result.request_id, 42);
        assert_eq!(result.child_id, 7);
        assert_eq!(result.status, ResponseStatus::Ok);
        assert!(is_hash_payload(&result.hash));
        let (frame, used) = decode_frame(&output, cap()).unwrap();
        assert_eq!(used, output.len());
        assert_eq!(parse_response(&frame).unwrap().payload, result.hash);
    }

    #[test]
    fn served_hash_matches_the_parent_engine_render() {
        let source = "<html><body><p>Local duplication check</p></body></html>";
        let page = gudea_browser::render_html_source(source, CHILD_VIEWPORT_WIDTH).unwrap();
        let expected = pixel_hash(
            page.canvas.width(),
            page.canvas.height(),
            page.canvas.pixels(),
        );
        assert_eq!(handle_request(&request(source), 7).payload, expected);
    }

    #[test]
    fn malformed_input_still_gets_one_error_response() {
        let mut input = std::io::Cursor::new(vec![0u8; IPC_HEADER_LEN + 2]);
        let mut output = Vec::new();
        let result = serve_one_request(7, &mut input, &mut output, cap()).unwrap();
        assert_eq!(result.status, ResponseStatus::Error);
        assert_eq!(result.request_id, 0);
        let (frame, _) = decode_frame(&output, cap()).unwrap();
        assert_eq!(
            parse_response(&frame).unwrap().status,
            ResponseStatus::Error
        );
    }
}
