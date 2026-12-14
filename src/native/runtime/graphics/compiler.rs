//! One compiler per device. The owner is the only publisher of live states.
//! Dropping the last context disconnects queued work and joins the worker
//! before the Vulkan device (including borrowed host devices) can disappear.
use super::super::{Result, adapter::Adapter};
use super::{Pipeline, PipelineKey, Pipelines, SurfaceKey};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::mpsc, thread};

type Compiled = std::result::Result<Pipeline, String>;
enum Request {
    Build(SurfaceKey, mpsc::Sender<Compiled>),
    Notify(Box<dyn FnOnce() + Send>),
}
struct Worker {
    sender: Option<mpsc::Sender<Request>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Worker {
    fn spawn(compile: impl Fn(SurfaceKey) -> Result<Pipeline> + Send + 'static) -> Result<Self> {
        let (sender, requests) = mpsc::channel::<Request>();
        let thread = thread::Builder::new()
            .name("tileink-shaders".into())
            .spawn(move || {
                for request in requests {
                    match request {
                        Request::Build(spec, result) => {
                            if result
                                .send(compile(spec).map_err(|e| e.to_string()))
                                .is_err()
                            {
                                break;
                            }
                        }
                        Request::Notify(wake) => wake(),
                    }
                }
            })?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}
#[derive(Default)]
pub(super) struct Compiler {
    pending: RefCell<HashMap<PipelineKey, mpsc::Receiver<Compiled>>>,
    worker: RefCell<Option<Worker>>,
}
impl Compiler {
    pub(super) fn take(&self, key: PipelineKey) -> Option<Result<Pipeline>> {
        let response = self.pending.borrow_mut().remove(&key)?;
        Some(
            response
                .recv()
                .map_err(Into::into)
                .and_then(|v| v.map_err(Into::into)),
        )
    }
}
impl Pipelines {
    pub(crate) fn notify(&self, wake: impl FnOnce() + Send + 'static) {
        if let Some(sender) = self
            .compiler
            .worker
            .borrow()
            .as_ref()
            .and_then(|w| w.sender.as_ref())
        {
            if let Err(mpsc::SendError(Request::Notify(wake))) =
                sender.send(Request::Notify(Box::new(wake)))
            {
                wake();
            }
        } else {
            wake();
        }
    }
    pub(crate) fn prepare(&self, adapter: &Adapter, spec: SurfaceKey) -> Result<bool> {
        use std::collections::hash_map::Entry;
        let key = PipelineKey::from(spec);
        if self.states.borrow().contains_key(&key) {
            return Ok(true);
        }
        match self.compiler.pending.borrow_mut().entry(key) {
            Entry::Vacant(slot) => {
                let mut worker = self.compiler.worker.borrow_mut();
                if worker.is_none() {
                    *worker = Some(Worker::spawn(adapter.graphics_compiler())?);
                }
                let tx = worker
                    .as_ref()
                    .and_then(|w| w.sender.as_ref())
                    .ok_or("compiler stopped")?;
                let (send, recv) = mpsc::channel();
                tx.send(Request::Build(spec, send))
                    .map_err(|_| "shader compiler unavailable")?;
                slot.insert(recv);
                Ok(false)
            }
            Entry::Occupied(slot) => {
                let result = match slot.get().try_recv() {
                    Ok(result) => result,
                    Err(mpsc::TryRecvError::Empty) => return Ok(false),
                    Err(mpsc::TryRecvError::Disconnected) => Err("shader compiler stopped".into()),
                };
                slot.remove();
                self.states.borrow_mut().insert(key, Rc::new(result?));
                Ok(true)
            }
        }
    }
}
