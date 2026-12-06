use crate::pipe_client::HookRuntime;
use crate::shm::read_boot_config;
use serde_json::Value;
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

pub type OkmRpcHandler = Option<
    unsafe extern "C" fn(
        req_id: i64,
        method: *const c_char,
        params_json: *const c_char,
        user_data: *mut c_void,
    ),
>;

struct CallbackCtx {
    handler: unsafe extern "C" fn(i64, *const c_char, *const c_char, *mut c_void),
    user_data: usize,
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_read_boot_config(
    pid: u32,
    buf: *mut c_char,
    buf_len: usize,
) -> i32 {
    let res = catch_unwind(AssertUnwindSafe(|| match read_boot_config(pid) {
        Ok(json) => {
            let bytes = json.as_bytes();
            let needed = bytes.len() + 1;
            if buf.is_null() || buf_len < needed {
                return -(needed as i32);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, bytes.len());
            *buf.add(bytes.len()) = 0;
            0
        }
        Err(_) => 1,
    }));
    res.unwrap_or(2)
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_connect(
    pipe_name: *const c_char,
    handler: OkmRpcHandler,
    user_data: *mut c_void,
) -> *mut HookRuntime {
    if pipe_name.is_null() {
        return std::ptr::null_mut();
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Ok(pipe_str) = CStr::from_ptr(pipe_name).to_str() else {
            return std::ptr::null_mut();
        };

        let ctx = handler.map(|h| {
            Arc::new(CallbackCtx {
                handler: h,
                user_data: user_data as usize,
            })
        });

        let rust_handler = Arc::new(move |req: okm_protocol::JsonRpcRequest| {
            if let Some(ref cb) = ctx {
                let Ok(c_method) = CString::new(req.method) else {
                    return;
                };
                let params_str = serde_json::to_string(&req.params).unwrap_or_else(|_| "{}".into());
                let Ok(c_params) = CString::new(params_str) else {
                    return;
                };
                (cb.handler)(
                    req.id,
                    c_method.as_ptr(),
                    c_params.as_ptr(),
                    cb.user_data as *mut c_void,
                );
            }
        });

        match HookRuntime::connect(pipe_str, rust_handler) {
            Ok(rt) => Box::into_raw(Box::new(rt)),
            Err(_) => std::ptr::null_mut(),
        }
    }));
    res.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_reply_ok(
    rt: *mut HookRuntime,
    req_id: i64,
    result_json: *const c_char,
) -> i32 {
    if rt.is_null() {
        return -1;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let rt_ref = &*rt;
        let val: Value = if result_json.is_null() {
            Value::Null
        } else {
            let Ok(s) = CStr::from_ptr(result_json).to_str() else {
                let _ = rt_ref.reply_err(req_id, -32603, "Hook produced invalid UTF-8 payload", None);
                return -2;
            };
            match serde_json::from_str(s) {
                Ok(v) => v,
                Err(_) => {
                    let _ = rt_ref.reply_err(req_id, -32603, "Hook produced invalid JSON payload", None);
                    return -3;
                }
            }
        };
        if rt_ref.reply_ok(req_id, val).is_ok() {
            0
        } else {
            -4
        }
    }));
    res.unwrap_or(-5)
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_reply_err(
    rt: *mut HookRuntime,
    req_id: i64,
    code: i32,
    message: *const c_char,
    data_json: *const c_char,
) -> i32 {
    if rt.is_null() {
        return -1;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let rt_ref = &*rt;
        let msg = if message.is_null() {
            "unknown error"
        } else {
            match CStr::from_ptr(message).to_str() {
                Ok(s) => s,
                Err(_) => return -2,
            }
        };
        let data: Option<Value> = if data_json.is_null() {
            None
        } else {
            match CStr::from_ptr(data_json)
                .to_str()
                .ok()
                .and_then(|s| serde_json::from_str(s).ok())
            {
                Some(v) => Some(v),
                None => return -3,
            }
        };
        if rt_ref.reply_err(req_id, code, msg, data).is_ok() {
            0
        } else {
            -4
        }
    }));
    res.unwrap_or(-5)
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_notify(
    rt: *mut HookRuntime,
    method: *const c_char,
    params_json: *const c_char,
) -> i32 {
    if rt.is_null() || method.is_null() {
        return -1;
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let rt_ref = &*rt;
        let Ok(method_str) = CStr::from_ptr(method).to_str() else {
            return -2;
        };
        let params: Value = if params_json.is_null() {
            Value::Object(Default::default())
        } else {
            match CStr::from_ptr(params_json)
                .to_str()
                .ok()
                .and_then(|s| serde_json::from_str(s).ok())
            {
                Some(v) => v,
                None => return -3,
            }
        };
        if rt_ref.notify(method_str, params).is_ok() {
            0
        } else {
            -4
        }
    }));
    res.unwrap_or(-5)
}

#[no_mangle]
pub unsafe extern "C" fn okm_rt_destroy(rt: *mut HookRuntime) {
    if !rt.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Box::from_raw(rt));
        }));
    }
}
