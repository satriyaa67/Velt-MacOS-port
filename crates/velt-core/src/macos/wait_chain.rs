//! Process wait-chain inspection using Mach thread states (best-effort, entitlement-aware).

pub use crate::macos::models::{WaitChainNode, WaitChainReport};

use crate::{CoreError, ProcessKey};

pub fn analyze_wait_chain(pid: u32) -> Result<WaitChainReport, CoreError> {
    analyze_process_wait_chain(ProcessKey::new(pid, 0))
}

pub fn analyze_process_wait_chain(key: ProcessKey) -> Result<WaitChainReport, CoreError> {
    if key.pid == 0 || key.pid > i32::MAX as u32 {
        return Err(CoreError::NotFound);
    }
    let threads = crate::inspect_process_threads(key.pid).map_err(|e| {
        if matches!(e, CoreError::AccessDenied) { e } else { e }
    })?;
    let queried = threads.len();
    let waiting = threads.iter().filter(|t| matches!(t.state, crate::ThreadState::Waiting)).count();
    // Darwin does not expose Windows WCT's cross-thread object-wait graph; report real
    // waiting thread counts and each thread as an observed node with its current state.
    let nodes: Vec<WaitChainNode> = threads
        .iter()
        .filter(|t| matches!(t.state, crate::ThreadState::Waiting | crate::ThreadState::Running))
        .take(128)
        .map(|t| WaitChainNode {
            tid: t.tid,
            object_type: match t.state {
                crate::ThreadState::Running => "Running",
                _ => "Thread",
            },
            object_status: if matches!(t.state, crate::ThreadState::Waiting) { "Waiting" } else { "Running" },
            object_name: String::new(),
            is_deadlock: false,
        })
        .collect();
    let summary = format!(
        "{} threads inspected ({} waiting); cross-process wait graph requires task-for-pid inspection.",
        queried, waiting
    );
    Ok(WaitChainReport {
        key,
        queried_threads: queried,
        failed_threads: 0,
        skipped_threads: 0,
        is_deadlock: false,
        nodes,
        summary,
    })
}
