//! Publish jobs: one worker thread, a FIFO queue, the last 100 jobs in memory.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;

use crate::commands;
use crate::error::{Error, Result};
use crate::library::Library;

/// Jobs remembered, oldest dropped first.
const KEEP: usize = 100;
/// Threads hashing and compressing, as `gamefetch publish` defaults to.
const THREADS: usize = 4;

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Queued,
    Running,
    Done,
    Failed,
}

/// A publish job, as `GET /admin/v1/jobs/{id}` shows it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Job {
    pub id: String,
    pub game: String,
    pub version: String,
    pub state: State,
    pub message: String,
}

/// What the worker needs to run a job.
#[derive(Debug)]
struct Work {
    id: String,
    game: String,
    version: String,
    dir: PathBuf,
    delete_import: bool,
}

/// The job list and the worker's queue.
#[derive(Debug)]
pub(crate) struct Jobs {
    list: Arc<Mutex<VecDeque<Job>>>,
    queue: Sender<Work>,
}

impl Jobs {
    /// Starts the worker thread, which publishes into `lib`.
    pub(crate) fn start(lib: Library) -> Result<Self> {
        let list = Arc::new(Mutex::new(VecDeque::new()));
        let (queue, rx) = std::sync::mpsc::channel();
        let shared = Arc::clone(&list);
        std::thread::Builder::new()
            .name("publish".into())
            .spawn(move || worker(&lib, &rx, &shared))
            .map_err(Error::Thread)?;
        Ok(Self { list, queue })
    }

    /// Queues publishing `dir` as `game` `version`; returns the job id.
    pub(crate) fn submit(
        &self,
        game: &str,
        version: &str,
        dir: PathBuf,
        delete_import: bool,
    ) -> Result<String> {
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).map_err(Error::Random)?;
        let id = hex::encode(raw);
        {
            let mut list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
            if list.len() >= KEEP {
                list.pop_front();
            }
            list.push_back(Job {
                id: id.clone(),
                game: game.to_string(),
                version: version.to_string(),
                state: State::Queued,
                message: String::new(),
            });
        }
        let work = Work {
            id: id.clone(),
            game: game.to_string(),
            version: version.to_string(),
            dir,
            delete_import,
        };
        if self.queue.send(work).is_err() {
            update(
                &self.list,
                &id,
                State::Failed,
                "the publish worker stopped".into(),
            );
        }
        Ok(id)
    }

    /// The job `id`, if still remembered.
    pub(crate) fn get(&self, id: &str) -> Option<Job> {
        let list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        list.iter().find(|j| j.id == id).cloned()
    }
}

fn update(list: &Mutex<VecDeque<Job>>, id: &str, state: State, message: String) {
    let mut list = list.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(job) = list.iter_mut().find(|j| j.id == id) {
        job.state = state;
        job.message = message;
    }
}

/// Runs jobs one at a time, in order, until the queue's sender is dropped.
fn worker(lib: &Library, rx: &Receiver<Work>, list: &Mutex<VecDeque<Job>>) {
    while let Ok(work) = rx.recv() {
        update(list, &work.id, State::Running, String::new());
        tracing::info!(
            "admin: publishing {} {} from {}",
            work.game,
            work.version,
            work.dir.display()
        );
        let mut out = Vec::new();
        let (state, mut message) =
            match commands::publish(lib, &work.game, &work.version, &work.dir, THREADS, &mut out) {
                Ok(()) => (
                    State::Done,
                    String::from_utf8_lossy(&out).trim_end().to_string(),
                ),
                Err(e) => (State::Failed, super::chain(&e)),
            };
        if state == State::Done
            && work.delete_import
            && let Err(e) = std::fs::remove_dir_all(&work.dir)
        {
            message = format!("{message}; deleting the import failed: {e}");
        }
        if state == State::Failed {
            tracing::warn!("admin: publish {} failed: {message}", work.id);
        } else {
            tracing::info!("admin: publish {}: {message}", work.id);
        }
        update(list, &work.id, state, message);
    }
}
