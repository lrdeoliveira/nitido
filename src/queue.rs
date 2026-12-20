//! Fila de exportação: um vídeo por vez, numa linha de trabalho separada da janela.
use crate::pipeline::{self, Job, Progress};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Waiting,
    Running,
    /// Segundos gastos.
    Done(f32),
    Failed(String),
    Cancelled,
}

pub struct Item {
    pub name: String,
    pub detail: String,
    pub job: Job,
    pub progress: Progress,
    pub state: Mutex<State>,
}
impl Item {
    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }
}

#[derive(Clone, Default)]
pub struct Queue {
    items: Arc<Mutex<Vec<Arc<Item>>>>,
}

impl Queue {
    pub fn start(wake: impl Fn() + Send + 'static) -> Queue {
        let q = Queue::default();
        let items = q.items.clone();
        std::thread::spawn(move || {
            loop {
                let next = items.lock().unwrap().iter().find(|i| i.state() == State::Waiting).cloned();
                let Some(item) = next else {
                    std::thread::sleep(Duration::from_millis(150));
                    continue;
                };
                *item.state.lock().unwrap() = State::Running;
                wake();
                let t = Instant::now();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pipeline::run(&item.job, &item.progress)));
                *item.state.lock().unwrap() = match r {
                    Ok(Ok(())) => State::Done(t.elapsed().as_secs_f32()),
                    Ok(Err(e)) if e == pipeline::CANCELLED => State::Cancelled,
                    Ok(Err(e)) => State::Failed(e),
                    Err(_) => State::Failed("O processamento parou de repente.".into()),
                };
                wake();
            }
        });
        q
    }
    pub fn add(&self, name: String, detail: String, job: Job) {
        self.items.lock().unwrap().push(Arc::new(Item { name, detail, job, progress: Progress::default(), state: Mutex::new(State::Waiting) }));
    }
    pub fn list(&self) -> Vec<Arc<Item>> {
        self.items.lock().unwrap().clone()
    }
    pub fn busy(&self) -> usize {
        self.list().iter().filter(|i| matches!(i.state(), State::Waiting | State::Running)).count()
    }
    pub fn cancel(&self, i: &Item) {
        i.progress.cancel.store(true, Relaxed);
        let mut s = i.state.lock().unwrap();
        if *s == State::Waiting {
            *s = State::Cancelled;
        }
    }
    pub fn cancel_all(&self) {
        self.list().iter().for_each(|i| self.cancel(i));
    }
    pub fn remove(&self, item: &Arc<Item>) {
        self.items.lock().unwrap().retain(|i| !Arc::ptr_eq(i, item));
    }
    pub fn clear_finished(&self) {
        self.items.lock().unwrap().retain(|i| matches!(i.state(), State::Waiting | State::Running));
    }
    /// Recoloca na fila algo que falhou ou foi cancelado.
    pub fn retry(&self, item: &Arc<Item>) {
        self.remove(item);
        self.add(item.name.clone(), item.detail.clone(), item.job.clone());
    }
}
