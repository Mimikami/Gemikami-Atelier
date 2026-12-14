use crate::RuntimeError;
use okm_protocol::{
    decode_frame_len, encode_frame, JsonRpcNotification, JsonRpcRequest, JsonRpcResponse,
    RpcMessage,
};
use serde_json::Value;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE,
    HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

pub type RequestHandler = Arc<dyn Fn(JsonRpcRequest) + Send + Sync + 'static>;

struct PipeHandle(HANDLE);
unsafe impl Send for PipeHandle {}
unsafe impl Sync for PipeHandle {}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

struct EventHandle(HANDLE);
unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub struct HookRuntime {
    handle: Arc<PipeHandle>,
    write_lock: Mutex<()>,
    stop_flag: Arc<AtomicBool>,
    stop_event: Arc<EventHandle>,
    reader_thread: Option<JoinHandle<()>>,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_pipe_with_retry(pipe_name: &str) -> Result<HANDLE, RuntimeError> {
    let wide = to_wide_null(pipe_name);
    for attempt in 0..20 {
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_NONE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            return Ok(handle);
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_BUSY {
            unsafe {
                WaitNamedPipeW(wide.as_ptr(), 250);
            }
            continue;
        }
        if attempt < 19 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            continue;
        }
        return Err(RuntimeError::Win32(std::io::Error::from_raw_os_error(
            err as i32,
        )));
    }
    Err(RuntimeError::ConnectTimeout)
}

unsafe fn read_exact_overlapped(
    handle: HANDLE,
    read_event: HANDLE,
    stop_event: HANDLE,
    stop_flag: &AtomicBool,
    buf: &mut [u8],
) -> Result<(), RuntimeError> {
    let mut offset = 0usize;
    while offset < buf.len() {
        if stop_flag.load(Ordering::Acquire) {
            return Err(RuntimeError::Closed);
        }

        ResetEvent(read_event);
        let mut overlapped: OVERLAPPED = std::mem::zeroed();
        overlapped.hEvent = read_event;
        let mut bytes_read: u32 = 0;

        let ok = ReadFile(
            handle,
            buf[offset..].as_mut_ptr(),
            (buf.len() - offset) as u32,
            &mut bytes_read,
            &mut overlapped,
        );

        if ok == 0 {
            let err = GetLastError();
            if err != ERROR_IO_PENDING {
                return Err(RuntimeError::Win32(std::io::Error::from_raw_os_error(
                    err as i32,
                )));
            }
            let handles = [read_event, stop_event];
            let wait = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
            if wait == WAIT_OBJECT_0 + 1 {
                CancelIoEx(handle, &overlapped);
                let mut ignored: u32 = 0;
                let _ = GetOverlappedResult(handle, &overlapped, &mut ignored, 1);
                return Err(RuntimeError::Closed);
            }
            if wait != WAIT_OBJECT_0 {
                let wait_err = std::io::Error::last_os_error();
                CancelIoEx(handle, &overlapped);
                let mut ignored: u32 = 0;
                let _ = GetOverlappedResult(handle, &overlapped, &mut ignored, 1);
                return Err(RuntimeError::Win32(wait_err));
            }
            if GetOverlappedResult(handle, &overlapped, &mut bytes_read, 1) == 0 {
                return Err(RuntimeError::Win32(std::io::Error::last_os_error()));
            }
        }

        if bytes_read == 0 {
            return Err(RuntimeError::Closed);
        }
        offset += bytes_read as usize;
    }
    Ok(())
}

unsafe fn write_all_overlapped(
    handle: HANDLE,
    write_event: HANDLE,
    stop_event: HANDLE,
    stop_flag: &AtomicBool,
    buf: &[u8],
) -> Result<(), RuntimeError> {
    let mut offset = 0usize;
    while offset < buf.len() {
        if stop_flag.load(Ordering::Acquire) {
            return Err(RuntimeError::Closed);
        }
        ResetEvent(write_event);
        let mut overlapped: OVERLAPPED = std::mem::zeroed();
        overlapped.hEvent = write_event;
        let mut bytes_written: u32 = 0;

        let ok = WriteFile(
            handle,
            buf[offset..].as_ptr(),
            (buf.len() - offset) as u32,
            &mut bytes_written,
            &mut overlapped,
        );
        if ok == 0 {
            let err = GetLastError();
            if err != ERROR_IO_PENDING {
                return Err(RuntimeError::Win32(std::io::Error::from_raw_os_error(
                    err as i32,
                )));
            }
            let handles = [write_event, stop_event];
            let wait = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
            if wait == WAIT_OBJECT_0 + 1 {
                CancelIoEx(handle, &overlapped);
                let mut ignored: u32 = 0;
                let _ = GetOverlappedResult(handle, &overlapped, &mut ignored, 1);
                return Err(RuntimeError::Closed);
            }
            if wait != WAIT_OBJECT_0 {
                let wait_err = std::io::Error::last_os_error();
                CancelIoEx(handle, &overlapped);
                let mut ignored: u32 = 0;
                let _ = GetOverlappedResult(handle, &overlapped, &mut ignored, 1);
                return Err(RuntimeError::Win32(wait_err));
            }
            if GetOverlappedResult(handle, &overlapped, &mut bytes_written, 1) == 0 {
                return Err(RuntimeError::Win32(std::io::Error::last_os_error()));
            }
        }
        if bytes_written == 0 {
            return Err(RuntimeError::Closed);
        }
        offset += bytes_written as usize;
    }
    Ok(())
}

impl HookRuntime {
    pub fn connect(pipe_name: &str, handler: RequestHandler) -> Result<Self, RuntimeError> {
        let raw_handle = open_pipe_with_retry(pipe_name)?;
        let handle = Arc::new(PipeHandle(raw_handle));

        let stop_ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if stop_ev.is_null() {
            return Err(RuntimeError::Win32(std::io::Error::last_os_error()));
        }
        let stop_event = Arc::new(EventHandle(stop_ev));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let r_handle = Arc::clone(&handle);
        let r_stop_flag = Arc::clone(&stop_flag);
        let r_stop_event = Arc::clone(&stop_event);

        let reader_thread = std::thread::Builder::new()
            .name("okm-pipe-reader".to_string())
            .spawn(move || {
                let read_ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
                if read_ev.is_null() {
                    return;
                }
                let _read_ev_guard = EventHandle(read_ev);
                let mut hdr = [0u8; 4];

                loop {
                    if r_stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let res = unsafe {
                        read_exact_overlapped(
                            r_handle.0,
                            read_ev,
                            r_stop_event.0,
                            &r_stop_flag,
                            &mut hdr,
                        )
                    };
                    if res.is_err() {
                        break;
                    }
                    let len = match decode_frame_len(hdr) {
                        Ok(l) => l,
                        Err(_) => break,
                    };
                    let mut payload = vec![0u8; len];
                    let res = unsafe {
                        read_exact_overlapped(
                            r_handle.0,
                            read_ev,
                            r_stop_event.0,
                            &r_stop_flag,
                            &mut payload,
                        )
                    };
                    if res.is_err() {
                        break;
                    }
                    if let Ok(text) = std::str::from_utf8(&payload) {
                        if let Ok(RpcMessage::Request(req)) = RpcMessage::from_json_str(text) {
                            handler(req);
                        }
                    }
                }
            })
            .map_err(|e| RuntimeError::Win32(e))?;

        Ok(Self {
            handle,
            write_lock: Mutex::new(()),
            stop_flag,
            stop_event,
            reader_thread: Some(reader_thread),
        })
    }

    fn send_json_bytes(&self, payload: &[u8]) -> Result<(), RuntimeError> {
        if self.stop_flag.load(Ordering::Acquire) {
            return Err(RuntimeError::Closed);
        }
        let frame = encode_frame(payload)?;
        let _guard = self.write_lock.lock().map_err(|_| RuntimeError::Closed)?;
        unsafe {
            let write_ev = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if write_ev.is_null() {
                return Err(RuntimeError::Win32(std::io::Error::last_os_error()));
            }
            let _ev_guard = EventHandle(write_ev);
            write_all_overlapped(
                self.handle.0,
                write_ev,
                self.stop_event.0,
                &self.stop_flag,
                &frame,
            )
        }
    }

    pub fn reply_ok(&self, req_id: i64, result: Value) -> Result<(), RuntimeError> {
        let resp = JsonRpcResponse::ok(req_id, result);
        let bytes = serde_json::to_vec(&resp)?;
        self.send_json_bytes(&bytes)
    }

    pub fn reply_err(
        &self,
        req_id: i64,
        code: i32,
        message: impl Into<String>,
        data: Option<Value>,
    ) -> Result<(), RuntimeError> {
        let resp = JsonRpcResponse::err(req_id, code, message, data);
        let bytes = serde_json::to_vec(&resp)?;
        self.send_json_bytes(&bytes)
    }

    pub fn notify(&self, method: impl Into<String>, params: Value) -> Result<(), RuntimeError> {
        let notif = JsonRpcNotification::new(method, params);
        let bytes = serde_json::to_vec(&notif)?;
        self.send_json_bytes(&bytes)
    }

    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.stop_event.0);
            CancelIoEx(self.handle.0, std::ptr::null());
        }
        if let Some(join) = self.reader_thread.take() {
            let _ = join.join();
        }
    }
}

impl Drop for HookRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(crate) fn _check_send_sync() {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Sync>() {}
    assert_send::<HookRuntime>();
    assert_sync::<HookRuntime>();
    let _ = std::ptr::null::<c_void>();
}
