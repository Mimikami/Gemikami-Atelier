use okm_protocol::ERR_MAIN_THREAD_TIMEOUT;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

pub struct QueuedTask {
    pub task_id: u64,
    pub method: String,
    pub params_json: String,
}

type ReplySender = mpsc::SyncSender<Result<String, (i32, String)>>;

/// Thread-safe queue bridging Named Pipe background thread -> RGSS main thread tick.
pub struct MainThreadQueue {
    next_id: AtomicU64,
    queue: Mutex<VecDeque<QueuedTask>>,
    pending: Mutex<HashMap<u64, ReplySender>>,
}

impl Default for MainThreadQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl MainThreadQueue {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            queue: Mutex::new(VecDeque::new()),
            pending: Mutex::new(HashMap::new()),
        }
    }

    pub fn dispatch_and_wait(
        &self,
        method: String,
        params_json: String,
        timeout: Duration,
    ) -> Result<String, (i32, String)> {
        let task_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);

        {
            let mut p_guard = self
                .pending
                .lock()
                .map_err(|_| (-32603, "pending map poisoned".to_string()))?;
            p_guard.insert(task_id, tx);
        }
        {
            let mut q_guard = self
                .queue
                .lock()
                .map_err(|_| (-32603, "queue poisoned".to_string()))?;
            q_guard.push_back(QueuedTask {
                task_id,
                method,
                params_json,
            });
        }

        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(_) => {
                if let Ok(mut p_guard) = self.pending.lock() {
                    p_guard.remove(&task_id);
                }
                if let Ok(mut q_guard) = self.queue.lock() {
                    q_guard.retain(|t| t.task_id != task_id);
                }
                Err((
                    ERR_MAIN_THREAD_TIMEOUT,
                    "RGSS main thread tick timed out".to_string(),
                ))
            }
        }
    }

    /// Pops one queued task for Ruby `okm_poll_rpc()` on the main thread.
    pub fn try_pop_task(&self) -> Option<QueuedTask> {
        let mut guard = self.queue.lock().ok()?;
        guard.pop_front()
    }

    /// Completes a task from Ruby `okm_reply_rpc(task_id, ok, json)` on the main thread.
    pub fn complete_task(&self, task_id: u64, res: Result<String, (i32, String)>) -> bool {
        let tx = {
            let Ok(mut guard) = self.pending.lock() else {
                return false;
            };
            guard.remove(&task_id)
        };
        if let Some(sender) = tx {
            let _ = sender.send(res);
            true
        } else {
            false
        }
    }

    /// Convenience helper for synchronous native drain.
    pub fn drain_on_main_thread<F>(&self, mut executor: F)
    where
        F: FnMut(&str, &str) -> Result<String, (i32, String)>,
    {
        while let Some(task) = self.try_pop_task() {
            let res = executor(&task.method, &task.params_json);
            self.complete_task(task.task_id, res);
        }
    }
}
