use crate::backup::ExportProgress;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub state: &'static str,
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<ExportProgress>,
}

#[derive(Serialize)]
pub struct JobView {
    pub id: String,
    pub label: String,
    pub state: &'static str,
    pub total: usize,
    pub completed: usize,
    pub items: Vec<Item>,
}

pub struct Job {
    pub id: String,
    label: String,
    items: Mutex<Vec<Item>>,
    cancelled: AtomicBool,
    finished: AtomicBool,
}

impl Job {
    pub fn new(label: &str, targets: Vec<(String, String)>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            label: label.into(),
            items: Mutex::new(
                targets
                    .into_iter()
                    .map(|(id, name)| Item {
                        id,
                        name,
                        state: "queued",
                        message: None,
                        progress: None,
                    })
                    .collect(),
            ),
            cancelled: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn check_cancelled(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err("操作已取消".into());
        }
        Ok(())
    }

    pub fn update(&self, index: usize, state: &'static str, message: Option<String>) {
        let mut items = self.items.lock().unwrap();
        items[index].state = state;
        items[index].message = message;
        items[index].progress = None;
    }

    pub fn update_progress(&self, index: usize, progress: ExportProgress) {
        let mut items = self.items.lock().unwrap();
        items[index].message = None;
        items[index].progress = Some(progress);
    }

    pub fn run_items(
        &self,
        workers: usize,
        action: impl Fn(usize) -> Result<String, String> + Sync,
    ) {
        let total = self.items.lock().unwrap().len();
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers.clamp(1, total.max(1)) {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= total {
                            break;
                        }
                        if self.check_cancelled().is_err() {
                            self.update(index, "cancelled", None);
                            continue;
                        }
                        self.update(index, "running", None);
                        match action(index) {
                            Ok(message) => self.update(index, "done", Some(message)),
                            Err(message) => {
                                let state = if message.contains("操作已取消") {
                                    "cancelled"
                                } else {
                                    "failed"
                                };
                                self.update(index, state, Some(message));
                            }
                        }
                    }
                });
            }
        });
    }

    pub fn finish(&self) {
        self.finished.store(true, Ordering::Release);
    }

    pub fn view(&self) -> JobView {
        let items = self.items.lock().unwrap().clone();
        let completed = items
            .iter()
            .filter(|item| !matches!(item.state, "running" | "queued"))
            .count();
        let state = if !self.finished.load(Ordering::Acquire) {
            "running"
        } else if items.iter().any(|item| item.state == "failed") {
            "failed"
        } else if items.iter().any(|item| item.state == "cancelled") {
            "cancelled"
        } else {
            "done"
        };
        JobView {
            id: self.id.clone(),
            label: self.label.clone(),
            state,
            total: items.len(),
            completed,
            items,
        }
    }
}

#[derive(Default)]
pub struct Jobs {
    entries: VecDeque<Arc<Job>>,
}

impl Jobs {
    pub fn record(&mut self, job: Arc<Job>) {
        self.entries.push_front(job);
        self.entries.truncate(16);
    }

    pub fn views(&self) -> Vec<JobView> {
        self.entries.iter().map(|job| job.view()).collect()
    }

    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let job = self
            .entries
            .iter()
            .find(|job| job.id == id)
            .ok_or("任务不存在")?;
        job.cancel();
        Ok(())
    }
}
