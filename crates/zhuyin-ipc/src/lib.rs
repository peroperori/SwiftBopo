use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant};
use thiserror::Error;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
    FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::core::{PCWSTR, w};
use zhuyin_core::{EngineConfig, EngineResponse, InputMode, KeyEvent};

pub const PIPE_NAME: &str = r"\\.\pipe\SwiftBopoIpc";
/// Legacy Named Pipe name kept as a compatibility alias so already-running apps that still
/// have the pre-rename `GboardZhuyinPC\zhuyin_tsf_dll.dll` mapped in memory continue working
/// immediately after upgrading to SwiftBopo without restarting every app or rebooting Windows.
pub const LEGACY_PIPE_NAME: &str = r"\\.\pipe\GboardZhuyinPcIpc";
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const PIPE_POOL_SIZE: usize = 8;
const SERVER_IO_TIMEOUT_MS: u32 = 500;
const CLIENT_IO_TIMEOUT_MS: u32 = 800;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("Windows IPC error: {0}")]
    Win32(#[from] windows::core::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("IPC connection closed or frame truncated")]
    Disconnected,
    #[error("IPC frame too large: {0} bytes")]
    FrameTooLarge(usize),
}

impl IpcError {
    /// Returns true when the Named Pipe does not exist (i.e. `zhuyin-server.exe` is not running).
    pub fn is_pipe_not_found(&self) -> bool {
        matches!(self, IpcError::Win32(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcRequest {
    Ping,
    TestKey { event: KeyEvent },
    KeyEvent {
        event: KeyEvent,
        #[serde(default)]
        client_id: u64,
    },
    SetMode { mode: InputMode },
    UpdateCaret {
        x: i32,
        y: i32,
        height: i32,
        #[serde(default)]
        client_id: u64,
    },
    FocusChanged {
        focused: bool,
        #[serde(default)]
        client_id: u64,
    },
    Reset {
        #[serde(default)]
        client_id: u64,
    },
    GetConfig,
    UpdateConfig { config: EngineConfig },
    OpenSettings,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IpcResponse {
    Pong { version: String },
    TestKey { handled: bool },
    Engine(EngineResponse),
    Config(EngineConfig),
    Ack,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Write a 4-byte length-prefixed JSON frame to a Win32 pipe handle.
pub fn write_frame<T: Serialize>(handle: HANDLE, msg: &T) -> Result<(), IpcError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(payload.len()));
    }
    let len_bytes = (payload.len() as u32).to_le_bytes();
    write_all(handle, &len_bytes)?;
    write_all(handle, &payload)?;
    unsafe {
        let _ = FlushFileBuffers(handle);
    }
    Ok(())
}

/// Read a 4-byte length-prefixed JSON frame from a Win32 pipe handle.
pub fn read_frame<T: for<'de> Deserialize<'de>>(handle: HANDLE) -> Result<T, IpcError> {
    let mut len_buf = [0u8; 4];
    read_exact(handle, &mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    read_exact(handle, &mut payload)?;
    Ok(serde_json::from_slice(&payload)?)
}

fn write_all(handle: HANDLE, mut buf: &[u8]) -> Result<(), IpcError> {
    while !buf.is_empty() {
        let mut written = 0u32;
        unsafe {
            WriteFile(handle, Some(buf), Some(&mut written), None)?;
        }
        if written == 0 {
            return Err(IpcError::Disconnected);
        }
        buf = &buf[written as usize..];
    }
    Ok(())
}

fn read_exact(handle: HANDLE, mut buf: &mut [u8]) -> Result<(), IpcError> {
    while !buf.is_empty() {
        let mut read = 0u32;
        unsafe {
            ReadFile(handle, Some(buf), Some(&mut read), None)?;
        }
        if read == 0 {
            return Err(IpcError::Disconnected);
        }
        buf = &mut buf[read as usize..];
    }
    Ok(())
}

/// Lightweight client used by `zhuyin-tsf-dll` and `reload_server.ps1`.
pub struct IpcClient {
    pipe_name: String,
}

impl Default for IpcClient {
    fn default() -> Self {
        Self::new(PIPE_NAME)
    }
}

impl IpcClient {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        Self {
            pipe_name: pipe_name.into(),
        }
    }

    /// Perform a single request/response round-trip with bounded overlapped I/O timeouts
    /// so host applications can never freeze if the server is stalled or restarting.
    pub fn send(&self, req: &IpcRequest) -> Result<IpcResponse, IpcError> {
        let wide = to_wide_null(&self.pipe_name);
        let handle = self.connect_pipe(&wide)?;
        let event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(ev) => ev,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(IpcError::Win32(e));
            }
        };
        let res = (|| {
            write_frame_overlapped(handle, event, req, CLIENT_IO_TIMEOUT_MS)?;
            read_frame_overlapped::<IpcResponse>(handle, event, CLIENT_IO_TIMEOUT_MS)
        })();
        unsafe {
            let _ = CloseHandle(event);
            let _ = CloseHandle(handle);
        }
        res
    }

    fn connect_pipe(&self, wide_name: &[u16]) -> Result<HANDLE, IpcError> {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            let res = unsafe {
                CreateFileW(
                    PCWSTR(wide_name.as_ptr()),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    None,
                )
            };
            match res {
                Ok(h) if h != INVALID_HANDLE_VALUE => return Ok(h),
                Ok(_) => return Err(IpcError::Disconnected),
                Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(IpcError::Disconnected);
                    }
                    let rem_ms = (deadline - now).as_millis().clamp(1, 50) as u32;
                    unsafe {
                        let _ = WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), rem_ms);
                    }
                }
                Err(e) => return Err(IpcError::Win32(e)),
            }
        }
    }
}

fn read_exact_overlapped(
    handle: HANDLE,
    event: HANDLE,
    mut buf: &mut [u8],
    timeout_ms: u32,
) -> Result<(), IpcError> {
    while !buf.is_empty() {
        let mut ov = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        unsafe {
            let _ = ResetEvent(event);
        }
        let res = unsafe { ReadFile(handle, Some(buf), None, Some(&mut ov)) };
        let mut transferred = 0u32;
        match res {
            Ok(()) => unsafe {
                GetOverlappedResult(handle, &ov, &mut transferred, true)?;
            },
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
                if wait == WAIT_OBJECT_0 {
                    unsafe {
                        GetOverlappedResult(handle, &ov, &mut transferred, false)?;
                    }
                } else {
                    unsafe {
                        let _ = CancelIo(handle);
                        let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                    }
                    return Err(IpcError::Disconnected);
                }
            }
            Err(e) => return Err(IpcError::Win32(e)),
        }
        if transferred == 0 {
            return Err(IpcError::Disconnected);
        }
        buf = &mut buf[transferred as usize..];
    }
    Ok(())
}

fn write_all_overlapped(
    handle: HANDLE,
    event: HANDLE,
    mut buf: &[u8],
    timeout_ms: u32,
) -> Result<(), IpcError> {
    while !buf.is_empty() {
        let mut ov = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        unsafe {
            let _ = ResetEvent(event);
        }
        let res = unsafe { WriteFile(handle, Some(buf), None, Some(&mut ov)) };
        let mut transferred = 0u32;
        match res {
            Ok(()) => unsafe {
                GetOverlappedResult(handle, &ov, &mut transferred, true)?;
            },
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
                if wait == WAIT_OBJECT_0 {
                    unsafe {
                        GetOverlappedResult(handle, &ov, &mut transferred, false)?;
                    }
                } else {
                    unsafe {
                        let _ = CancelIo(handle);
                        let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                    }
                    return Err(IpcError::Disconnected);
                }
            }
            Err(e) => return Err(IpcError::Win32(e)),
        }
        if transferred == 0 {
            return Err(IpcError::Disconnected);
        }
        buf = &buf[transferred as usize..];
    }
    Ok(())
}

fn read_frame_overlapped<T: for<'de> Deserialize<'de>>(
    handle: HANDLE,
    event: HANDLE,
    timeout_ms: u32,
) -> Result<T, IpcError> {
    let mut len_buf = [0u8; 4];
    read_exact_overlapped(handle, event, &mut len_buf, timeout_ms)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    read_exact_overlapped(handle, event, &mut payload, timeout_ms)?;
    Ok(serde_json::from_slice(&payload)?)
}

fn write_frame_overlapped<T: Serialize>(
    handle: HANDLE,
    event: HANDLE,
    msg: &T,
    timeout_ms: u32,
) -> Result<(), IpcError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(payload.len()));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&payload);
    write_all_overlapped(handle, event, &frame, timeout_ms)?;
    Ok(())
}

struct PipeSlot {
    handle: HANDLE,
    event: HANDLE,
    overlapped: Box<OVERLAPPED>,
    pending_connect: bool,
    ready: bool,
}

impl PipeSlot {
    fn start_connect(&mut self) -> Result<(), IpcError> {
        self.pending_connect = false;
        self.ready = false;
        *self.overlapped = OVERLAPPED {
            hEvent: self.event,
            ..Default::default()
        };
        unsafe {
            let _ = ResetEvent(self.event);
        }
        let res = unsafe { ConnectNamedPipe(self.handle, Some(self.overlapped.as_mut())) };
        match res {
            Ok(()) => {
                self.ready = true;
                Ok(())
            }
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {
                self.ready = true;
                Ok(())
            }
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                self.pending_connect = true;
                Ok(())
            }
            Err(e) => Err(IpcError::Win32(e)),
        }
    }
}

/// Overlapped multi-instance Named Pipe server loop.
/// Uses `FILE_FLAG_OVERLAPPED` + `WaitForMultipleObjects` across `PIPE_POOL_SIZE` listening
/// instances so the server always wakes on whichever instance Windows NPFS actually connects,
/// and applies per-frame timeouts so a stalled client can never wedge the server.
/// Uses an explicit SDDL Security Descriptor granting Everyone (WD), All App Packages (AC / UWP),
/// and Low Integrity (LW) access so medium/low-integrity apps can always connect even if the
/// server was launched from an elevated installer.
pub fn run_pipe_server<F>(pipe_name: &str, mut handler: F) -> Result<(), IpcError>
where
    F: FnMut(IpcRequest) -> (IpcResponse, bool),
{
    let wide = to_wide_null(pipe_name);

    // SDDL: Allow Generic All to Everyone (WD), All Application Packages (AC), and Restricted App Packages,
    // plus Low Mandatory Label so UWP/AppContainer and non-elevated apps never get ERROR_ACCESS_DENIED.
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let has_sd = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:(A;;GA;;;WD)(A;;GA;;;AC)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok()
    };
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    let sa_ptr = if has_sd {
        Some(&sa as *const SECURITY_ATTRIBUTES)
    } else {
        None
    };

    let create_instance = || -> Result<HANDLE, IpcError> {
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                50,
                sa_ptr,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            Err(IpcError::Win32(windows::core::Error::from_win32()))
        } else {
            Ok(h)
        }
    };

    let loop_res = (|| -> Result<(), IpcError> {
        let mut slots: Vec<PipeSlot> = Vec::with_capacity(PIPE_POOL_SIZE);
        for _ in 0..PIPE_POOL_SIZE {
            let handle = create_instance()?;
            let event = unsafe { CreateEventW(None, true, false, None)? };
            let mut slot = PipeSlot {
                handle,
                event,
                overlapped: Box::new(OVERLAPPED::default()),
                pending_connect: false,
                ready: false,
            };
            slot.start_connect()?;
            slots.push(slot);
        }

        let events: Vec<HANDLE> = slots.iter().map(|s| s.event).collect();
        let mut should_exit = false;

        while !should_exit {
            let idx = if let Some(ready_idx) = slots.iter().position(|s| s.ready) {
                ready_idx
            } else {
                let wait = unsafe { WaitForMultipleObjects(&events, false, INFINITE) };
                let raw = wait.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                if raw >= slots.len() {
                    break;
                }
                raw
            };

            let slot = &mut slots[idx];
            let connected = if slot.ready {
                slot.ready = false;
                true
            } else if slot.pending_connect {
                slot.pending_connect = false;
                let mut bytes = 0u32;
                unsafe { GetOverlappedResult(slot.handle, slot.overlapped.as_ref(), &mut bytes, false) }
                    .is_ok()
            } else {
                false
            };

            if connected {
                if let Ok(req) =
                    read_frame_overlapped::<IpcRequest>(slot.handle, slot.event, SERVER_IO_TIMEOUT_MS)
                {
                    let (resp, exit_flag) = handler(req);
                    should_exit = exit_flag;
                    if write_frame_overlapped(
                        slot.handle,
                        slot.event,
                        &resp,
                        SERVER_IO_TIMEOUT_MS,
                    )
                    .is_ok()
                    {
                        // Wait until the client reads the response bytes before disconnecting the pipe,
                        // otherwise DisconnectNamedPipe discards unread bytes and fails the client with ERROR_PIPE_NOT_CONNECTED.
                        unsafe {
                            let _ = FlushFileBuffers(slot.handle);
                        }
                    }
                }
            }

            unsafe {
                let _ = DisconnectNamedPipe(slot.handle);
            }

            if !should_exit {
                // Re-arm this pipe instance for the next client; recreate handle if broken.
                if slot.start_connect().is_err() {
                    unsafe {
                        let _ = CloseHandle(slot.handle);
                    }
                    slot.handle = create_instance()?;
                    slot.start_connect()?;
                }
            }
        }

        // Cleanly cancel any pending overlapped connects before dropping OVERLAPPED structs
        for slot in &mut slots {
            if slot.pending_connect {
                let mut bytes = 0u32;
                unsafe {
                    let _ = CancelIo(slot.handle);
                    let _ = GetOverlappedResult(slot.handle, slot.overlapped.as_ref(), &mut bytes, true);
                }
            }
            unsafe {
                let _ = DisconnectNamedPipe(slot.handle);
                let _ = CloseHandle(slot.handle);
                let _ = CloseHandle(slot.event);
            }
        }
        Ok(())
    })();

    if has_sd && !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }
    loop_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn named_pipe_ping_and_shutdown_roundtrip() {
        let pipe = format!(r"\\.\pipe\SwiftBopoTest_{}", std::process::id());
        let srv_pipe = pipe.clone();
        let handle = thread::spawn(move || {
            run_pipe_server(&srv_pipe, |req| match req {
                IpcRequest::Ping => (
                    IpcResponse::Pong {
                        version: "test".into(),
                    },
                    false,
                ),
                IpcRequest::Shutdown => (IpcResponse::Ack, true),
                _ => (IpcResponse::Ack, false),
            })
        });

        thread::sleep(Duration::from_millis(60));
        let client = IpcClient::new(&pipe);
        for _ in 0..100 {
            let pong = client.send(&IpcRequest::Ping).unwrap();
            assert!(matches!(pong, IpcResponse::Pong { version } if version == "test"));
        }
        let ack = client.send(&IpcRequest::Shutdown).unwrap();
        assert!(matches!(ack, IpcResponse::Ack));
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn named_pipe_concurrent_multi_client_burst() {
        let pipe = format!(r"\\.\pipe\SwiftBopoBurstTest_{}", std::process::id());
        let srv_pipe = pipe.clone();
        let server = thread::spawn(move || {
            run_pipe_server(&srv_pipe, |req| match req {
                IpcRequest::Ping => (
                    IpcResponse::Pong {
                        version: "burst".into(),
                    },
                    false,
                ),
                IpcRequest::Shutdown => (IpcResponse::Ack, true),
                _ => (IpcResponse::Ack, false),
            })
        });

        thread::sleep(Duration::from_millis(60));
        let mut workers = Vec::new();
        for _ in 0..8 {
            let p = pipe.clone();
            workers.push(thread::spawn(move || {
                let c = IpcClient::new(&p);
                for _ in 0..40 {
                    let resp = c.send(&IpcRequest::Ping).unwrap();
                    assert!(matches!(resp, IpcResponse::Pong { version } if version == "burst"));
                }
            }));
        }
        for w in workers {
            w.join().unwrap();
        }
        let client = IpcClient::new(&pipe);
        let ack = client.send(&IpcRequest::Shutdown).unwrap();
        assert!(matches!(ack, IpcResponse::Ack));
        server.join().unwrap().unwrap();
    }

    #[test]
    fn client_times_out_instead_of_hanging_on_stalled_server() {
        let pipe = format!(r"\\.\pipe\SwiftBopoStallTest_{}", std::process::id());
        let srv_pipe = pipe.clone();
        let server = thread::spawn(move || {
            run_pipe_server(&srv_pipe, |req| match req {
                IpcRequest::Ping => {
                    // Simulate a stalled handler longer than CLIENT_IO_TIMEOUT_MS
                    thread::sleep(Duration::from_millis(1400));
                    (IpcResponse::Ack, false)
                }
                IpcRequest::Shutdown => (IpcResponse::Ack, true),
                _ => (IpcResponse::Ack, false),
            })
        });

        thread::sleep(Duration::from_millis(60));
        let client = IpcClient::new(&pipe);
        let t0 = Instant::now();
        let res = client.send(&IpcRequest::Ping);
        let elapsed = t0.elapsed();
        assert!(res.is_err(), "stalled server should trigger client timeout");
        assert!(
            elapsed < Duration::from_millis(1300),
            "client should return promptly on timeout, took {elapsed:?}"
        );

        // Give the stalled handler time to finish, then cleanly shut down the server
        thread::sleep(Duration::from_millis(700));
        let _ = client.send(&IpcRequest::Shutdown);
        let _ = server.join();
    }
}
