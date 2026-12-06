#ifndef OKM_RUNTIME_H
#define OKM_RUNTIME_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OkmRuntime OkmRuntime;

/// Callback invoked when the host sends a JSON-RPC 2.0 request.
typedef void (*OkmRpcHandler)(
    int64_t req_id,
    const char* method,
    const char* params_json,
    void* user_data
);

/// Reads the BootConfig JSON written by the host into shared memory (`Local\OKM_Boot_<pid>`).
/// Returns 0 on success. If `buf_len` is too small, returns the negative required size.
/// Returns a positive error code on other failures.
int32_t okm_rt_read_boot_config(uint32_t pid, char* buf, size_t buf_len);

/// Connects to the host Named Pipe and starts the background reader thread.
/// Returns NULL on failure.
OkmRuntime* okm_rt_connect(
    const char* pipe_name,
    OkmRpcHandler handler,
    void* user_data
);

/// Sends a successful JSON-RPC 2.0 response to the host.
int32_t okm_rt_reply_ok(OkmRuntime* rt, int64_t req_id, const char* result_json);

/// Sends an error JSON-RPC 2.0 response to the host.
int32_t okm_rt_reply_err(
    OkmRuntime* rt,
    int64_t req_id,
    int32_t code,
    const char* message,
    const char* data_json
);

/// Sends a JSON-RPC 2.0 notification to the host.
int32_t okm_rt_notify(OkmRuntime* rt, const char* method, const char* params_json);

/// Disconnects and frees all resources associated with `rt`.
void okm_rt_destroy(OkmRuntime* rt);

#ifdef __cplusplus
}
#endif

#endif // OKM_RUNTIME_H
