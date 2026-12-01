use crate::i18n::{tr, trf};
use super::{
    rex_ai_wide, RexAiHttpFailure, RexAiHttpHandle, WinHttpConnect, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, rex_ai_stopped_text,
};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

const ASYNC: u32 = 0x1000_0000;
const OPTION_CONTEXT: u32 = 45;
const HANDLE_CLOSING: u32 = 0x0000_0800;
const HEADERS_AVAILABLE: u32 = 0x0002_0000;
const READ_COMPLETE: u32 = 0x0008_0000;
const REQUEST_ERROR: u32 = 0x0020_0000;
const SEND_COMPLETE: u32 = 0x0040_0000;
const NOTIFICATIONS: u32 =
    0x0000_0c00 | HEADERS_AVAILABLE | READ_COMPLETE | REQUEST_ERROR | SEND_COMPLETE;
const READ_SIZE: usize = 8192;

type StatusCallback = unsafe extern "system" fn(*mut c_void, usize, u32, *mut c_void, u32);

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpSetStatusCallback(
        request: *mut c_void,
        callback: Option<StatusCallback>,
        notifications: u32,
        reserved: usize,
    ) -> usize;
}

#[repr(C)]
struct AsyncError {
    operation: usize,
    error: u32,
}

enum Notice {
    Complete(u32, u32),
    Error(u32),
}

struct Buffers {
    headers: Vec<u16>,
    payload: Box<[u8]>,
    read: UnsafeCell<[u8; READ_SIZE]>,
    notices: Sender<Notice>,
}

unsafe extern "system" fn on_status(
    _handle: *mut c_void,
    context: usize,
    status: u32,
    info: *mut c_void,
    size: u32,
) {
    let Some(buffers) = NonNull::new(context as *mut Buffers) else {
        return;
    };
    if status == HANDLE_CLOSING {
        // WinHTTP sends this last, after it is finished with every request buffer.
        drop(unsafe { Box::from_raw(buffers.as_ptr()) });
        return;
    }
    let notice = match status {
        SEND_COMPLETE | HEADERS_AVAILABLE | READ_COMPLETE => Notice::Complete(status, size),
        REQUEST_ERROR if !info.is_null() && size as usize >= size_of::<AsyncError>() => {
            Notice::Error(unsafe { info.cast::<AsyncError>().read_unaligned() }.error)
        }
        _ => return,
    };
    let _ = unsafe { buffers.as_ref() }.notices.send(notice);
}

struct AsyncRequest {
    handle: RexAiHttpHandle,
    buffers: NonNull<Buffers>,
    notices: Receiver<Notice>,
}

impl AsyncRequest {
    fn new(
        handle: RexAiHttpHandle,
        headers: Vec<u16>,
        payload: &[u8],
    ) -> Result<Self, RexAiHttpFailure> {
        if unsafe { WinHttpSetStatusCallback(handle.0, Some(on_status), NOTIFICATIONS, 0) }
            == usize::MAX
        {
            return Err(RexAiHttpFailure::windows(tr("ai.http.configure_request")));
        }
        let (sender, notices) = mpsc::channel();
        let buffers = NonNull::new(Box::into_raw(Box::new(Buffers {
            headers,
            payload: payload.into(),
            read: UnsafeCell::new([0; READ_SIZE]),
            notices: sender,
        })))
        .expect("Box always contains a non-null pointer");
        let context = buffers.as_ptr() as usize;
        if unsafe {
            WinHttpSetOption(
                handle.0,
                OPTION_CONTEXT,
                (&context as *const usize).cast(),
                size_of::<usize>() as u32,
            )
        } == 0
        {
            let error = RexAiHttpFailure::windows(tr("ai.http.configure_request_context"));
            drop(unsafe { Box::from_raw(buffers.as_ptr()) });
            return Err(error);
        }
        // Transfer ownership to the closing notification. The worker owns the
        // handle and is the only thread that can start operations or close it.
        Ok(Self {
            handle,
            buffers,
            notices,
        })
    }

    fn wait(
        &self,
        started: i32,
        expected: u32,
        stage: &str,
        canceled: Option<&AtomicBool>,
    ) -> Result<u32, RexAiHttpFailure> {
        if started == 0 {
            return Err(RexAiHttpFailure::windows(stage));
        }
        loop {
            check_canceled(canceled)?;
            match self.notices.recv_timeout(Duration::from_millis(25)) {
                Ok(Notice::Complete(event, size)) if event == expected => return Ok(size),
                Ok(Notice::Error(code)) => {
                    return Err(RexAiHttpFailure::from_windows_code(stage, code as i32))
                }
                Ok(Notice::Complete(_, _)) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(trf("ai.http.stage_connection_closed", &[&stage]).into())
                }
            }
        }
    }

    fn send(&self, canceled: Option<&AtomicBool>) -> Result<(), RexAiHttpFailure> {
        check_canceled(canceled)?;
        let buffers = unsafe { self.buffers.as_ref() };
        let len = buffers.payload.len() as u32;
        let sent = unsafe {
            WinHttpSendRequest(
                self.handle.0,
                buffers.headers.as_ptr(),
                (buffers.headers.len() - 1) as u32,
                buffers.payload.as_ptr().cast(),
                len,
                len,
                self.buffers.as_ptr() as usize,
            )
        };
        self.wait(sent, SEND_COMPLETE, tr("ai.http.send_request"), canceled)?;
        check_canceled(canceled)?;
        let receiving = unsafe { WinHttpReceiveResponse(self.handle.0, null_mut()) };
        self.wait(receiving, HEADERS_AVAILABLE, tr("ai.http.receive_provider_response"), canceled)?;
        Ok(())
    }

    fn response(&self, canceled: Option<&AtomicBool>) -> Result<(u32, Vec<u8>), RexAiHttpFailure> {
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        if unsafe {
            WinHttpQueryHeaders(
                self.handle.0,
                19 | 0x2000_0000,
                null(),
                (&mut status as *mut u32).cast(),
                &mut len,
                null_mut(),
            )
        } == 0
        {
            return Err(tr("ai.http.could_not_determine_http_status").into());
        }
        let mut response = Vec::new();
        let read_buffer = unsafe { self.buffers.as_ref() }.read.get().cast::<u8>();
        let limit = if status == 200 { 2_000_000 } else { 16_384 };
        loop {
            check_canceled(canceled)?;
            let reading = unsafe {
                WinHttpReadData(
                    self.handle.0,
                    read_buffer.cast(),
                    READ_SIZE as u32,
                    null_mut(),
                )
            };
            let size = match self.wait(reading, READ_COMPLETE, tr("ai.http.read_response"), canceled)
            {
                Ok(size) => size as usize,
                Err(error) => {
                    check_canceled(canceled)?;
                    if status != 200 {
                        break;
                    }
                    return Err(error);
                }
            };
            if size == 0 {
                break;
            }
            if size > READ_SIZE {
                return Err(tr("ai.http.winhttp_returned_an_invalid_response_size").into());
            }
            if status == 200 && response.len() + size > limit {
                return Err(tr("ai.http.the_model_response_exceeds_2_mb").into());
            }
            // Only read this buffer after WinHTTP signals completion, and copy
            // the bytes before issuing another read into the same buffer.
            response.extend_from_slice(unsafe {
                std::slice::from_raw_parts(read_buffer, size.min(limit - response.len()))
            });
            if status != 200 && response.len() == limit {
                break;
            }
        }
        Ok((status, response))
    }
}

fn check_canceled(canceled: Option<&AtomicBool>) -> Result<(), RexAiHttpFailure> {
    if canceled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(rex_ai_stopped_text().into());
    }
    Ok(())
}

pub(super) fn post(
    host: &str,
    port: u16,
    path: &str,
    local: bool,
    headers: Vec<u16>,
    payload: &[u8],
    canceled: Option<&AtomicBool>,
) -> Result<(u32, Vec<u8>), RexAiHttpFailure> {
    check_canceled(canceled)?;
    let session = RexAiHttpHandle(unsafe {
        WinHttpOpen(
            rex_ai_wide("Rexplorer AI/1.0").as_ptr(),
            if local { 1 } else { 0 },
            null(),
            null(),
            ASYNC,
        )
    });
    if session.0.is_null() {
        return Err(RexAiHttpFailure::windows("WinHTTP"));
    }
    unsafe {
        WinHttpSetTimeouts(
            session.0,
            8000,
            8000,
            30000,
            if local { 180000 } else { 60000 },
        );
    }
    let connection =
        RexAiHttpHandle(unsafe { WinHttpConnect(session.0, rex_ai_wide(host).as_ptr(), port, 0) });
    if connection.0.is_null() {
        return Err(RexAiHttpFailure::windows(tr("ai.http.connect_to_provider")));
    }
    let request = RexAiHttpHandle(unsafe {
        WinHttpOpenRequest(
            connection.0,
            rex_ai_wide("POST").as_ptr(),
            rex_ai_wide(path).as_ptr(),
            null(),
            null(),
            null(),
            if local { 0 } else { 0x0080_0000 },
        )
    });
    if request.0.is_null() {
        return Err(RexAiHttpFailure::windows(tr("ai.http.create_request")));
    }
    let disable_redirects = 2u32;
    if unsafe { WinHttpSetOption(request.0, 63, (&disable_redirects as *const u32).cast(), 4) } == 0
    {
        return Err(tr("ai.http.could_not_disable_api_redirects").into());
    }
    let request = AsyncRequest::new(request, headers, payload)?;
    request.send(canceled)?;
    request.response(canceled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::thread;

    fn read_post(socket: &mut TcpStream) {
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            let size = socket.read(&mut buffer).unwrap();
            assert!(size > 0, "request ended before the POST body");
            request.extend_from_slice(&buffer[..size]);
            if let Some(headers_end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                if let Some(body) = request.get(headers_end + 4..headers_end + 6) {
                    assert_eq!(body, b"{}");
                    return;
                }
            }
            assert!(request.len() < 16_384, "unexpectedly large test request");
        }
    }

    #[test]
    fn async_post_reads_response_and_cancels_while_waiting_for_headers() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (waiting, waiting_rx) = mpsc::channel();
        let (closed, closed_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_post(&mut socket);
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK")
                .unwrap();
            drop(socket);
            let (mut socket, _) = listener.accept().unwrap();
            read_post(&mut socket);
            waiting.send(()).unwrap();
            let mut request = [0; 1024];
            loop {
                match socket.read(&mut request) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                        ) =>
                    {
                        break
                    }
                    Err(e) => panic!("canceled request was still connected: {e}"),
                }
            }
            closed.send(()).unwrap();
        });
        let send = move |flag: Option<&AtomicBool>| {
            post(
                "127.0.0.1",
                port,
                "/",
                true,
                rex_ai_wide("Content-Type: application/json\r\n"),
                b"{}",
                flag,
            )
        };
        let response = send(None).map_err(|error| error.message).unwrap();
        assert_eq!(response, (200, b"OK".to_vec()));
        let canceled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&canceled);
        let (outcome, outcome_rx) = mpsc::channel();
        let client = thread::spawn(move || {
            let result = send(Some(&flag)).map_err(|error| error.message);
            outcome.send(result).unwrap();
        });
        waiting_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        canceled.store(true, Ordering::Relaxed);
        assert_eq!(
            outcome_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Err(rex_ai_stopped_text().into())
        );
        closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        client.join().unwrap();
        server.join().unwrap();
    }
}
