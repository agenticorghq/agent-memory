//! The live pipeline's background worker (server and CLI §3): a write acknowledges once it is
//! durable; encode, appraise, link and consolidate run afterwards on this thread, never on the
//! caller's. An agent is queued after each of its writes, and once when it is first touched after
//! a start (to resume jobs whose leases survived a crash).

use std::collections::HashSet;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use agent_memory_core::Engine;

/// Queues agents for the background worker.
pub struct Background {
    tx: Mutex<Option<Sender<String>>>,
    seen: Mutex<HashSet<String>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Background {
    pub fn start(engine: Arc<Engine>) -> Arc<Background> {
        let (tx, rx) = channel::<String>();
        let thread = std::thread::Builder::new()
            .name("pipeline".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    // Take everything queued, once per agent.
                    let mut batch = vec![first];
                    while let Ok(more) = rx.recv_timeout(Duration::from_millis(1)) {
                        if !batch.contains(&more) {
                            batch.push(more);
                        }
                    }
                    for agent in batch {
                        if let Err(e) = agent_memory_core::pipeline::run_pending(&engine, &agent, false) {
                            eprintln!("agent-memoryd: pipeline for {agent}: {e}");
                        }
                    }
                }
            })
            .expect("spawn the pipeline thread");
        Arc::new(Background {
            tx: Mutex::new(Some(tx)),
            seen: Mutex::new(HashSet::new()),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Queues the agent after a write.
    pub fn notify(&self, agent: &str) {
        if let Ok(g) = self.tx.lock() {
            if let Some(tx) = g.as_ref() {
                let _ = tx.send(agent.to_string());
            }
        }
    }

    /// Queues the agent the first time this process sees it.
    pub fn first_touch(&self, agent: &str) {
        let first = self.seen.lock().map(|mut s| s.insert(agent.to_string())).unwrap_or(false);
        if first {
            self.notify(agent);
        }
    }

    /// Stops the worker after the queue is empty.
    pub fn stop(&self) {
        if let Ok(mut g) = self.tx.lock() {
            g.take();
        }
        if let Some(t) = self.thread.lock().ok().and_then(|mut t| t.take()) {
            let _ = t.join();
        }
    }
}
