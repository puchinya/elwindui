//! Issue #441: a `#[computed]` field that reads an `#[async_computed]` field follows its
//! completion (docs/specs/dsl_spec.md §3).

use elwindui::core::reactive::AsyncComputed;
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::task::{Context, Poll, Waker};

thread_local! {
    static RESULTS: RefCell<HashMap<i32, Result<i32, String>>> = RefCell::default();
    static WAKERS: RefCell<HashMap<i32, Waker>> = RefCell::default();
}

/// Stays pending until the test calls [`finish`] with the same `id`.
struct Load(i32);

impl Future for Load {
    type Output = Result<i32, String>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        match RESULTS.with_borrow_mut(|results| results.remove(&self.0)) {
            Some(result) => Poll::Ready(result),
            None => {
                WAKERS.with_borrow_mut(|wakers| wakers.insert(self.0, context.waker().clone()));
                Poll::Pending
            }
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

struct QueueDispatcher(Sender<Job>);

impl elwindui::core::task::Dispatcher for QueueDispatcher {
    fn enqueue(&self, job: Box<dyn FnOnce() + Send + 'static>) {
        self.0.send(job).unwrap();
    }
}

fn install_executor() -> Receiver<Job> {
    let (sender, receiver) = channel();
    elwindui::core::task::set_current(elwindui::core::task::LocalExecutor::new(QueueDispatcher(
        sender,
    )));
    receiver
}

fn finish(jobs: &Receiver<Job>, id: i32, result: Result<i32, String>) {
    RESULTS.with_borrow_mut(|results| results.insert(id, result));
    let waker = WAKERS.with_borrow_mut(|wakers| wakers.remove(&id));
    waker.expect("this load was started").wake();
    while let Ok(job) = jobs.try_recv() {
        job();
    }
}

async fn plus_hundred(value: AsyncComputed<i32>) -> Result<i32, String> {
    match value {
        AsyncComputed::Ready(value) => Ok(value + 100),
        _ => Err("not loaded".to_string()),
    }
}

#[elwindui::viewmodel]
mod load_vm {
    use super::{AsyncComputed, Load, plus_hundred};

    pub struct LoadViewModel {
        #[observable(default = 1i32)]
        id: i32,

        #[async_computed(expr = Load(id))]
        loaded: i32,

        #[computed(expr = match loaded {
            AsyncComputed::Loading => "loading".to_string(),
            AsyncComputed::Ready(value) => format!("{value}"),
            AsyncComputed::Failed(error) => format!("failed: {error}"),
        })]
        status: String,

        #[computed(expr = format!("[{status}]"))]
        label: String,

        #[async_computed(expr = plus_hundred(loaded))]
        derived: i32,
    }
}

#[test]
fn a_computed_chain_follows_an_async_completion() {
    let jobs = install_executor();
    let vm = LoadViewModel::new();
    assert_eq!(vm.label(), "[loading]");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = vm.subscribe_property_changed({
        let vm = Rc::downgrade(&vm);
        let seen = seen.clone();
        move |property| {
            let vm = vm.upgrade().unwrap();
            assert_eq!(vm.label(), "[10]", "notified before the chain was current");
            seen.borrow_mut().push(property);
        }
    });
    finish(&jobs, 1, Ok(10));
    assert_eq!(
        *seen.borrow(),
        [
            LoadViewModelProperty::status,
            LoadViewModelProperty::label,
            LoadViewModelProperty::derived,
            LoadViewModelProperty::loaded,
        ]
    );
    assert_eq!(vm.derived(), AsyncComputed::Ready(110));
}

#[test]
fn a_computed_field_follows_a_failure() {
    let jobs = install_executor();
    let vm = LoadViewModel::new();
    finish(&jobs, 1, Err("offline".to_string()));
    assert_eq!(vm.label(), "[failed: offline]");
}

#[test]
fn a_superseded_result_updates_nothing() {
    let jobs = install_executor();
    let vm = LoadViewModel::new();
    vm.set_id(2);

    let notifications = Rc::new(RefCell::new(0));
    let _subscription = vm.subscribe_property_changed({
        let notifications = notifications.clone();
        move |_| *notifications.borrow_mut() += 1
    });
    finish(&jobs, 1, Ok(10));
    assert_eq!(
        (vm.label().as_str(), *notifications.borrow()),
        ("[loading]", 0)
    );

    finish(&jobs, 2, Ok(20));
    assert_eq!(vm.label(), "[20]");

    // A rerun keeps the previous value until it completes.
    vm.set_id(3);
    assert_eq!(vm.label(), "[20]");
}

thread_local! {
    static RUNS: RefCell<i32> = const { RefCell::new(0) };
}

async fn count_run(previous: i32) -> Result<i32, String> {
    RUNS.with_borrow_mut(|runs| *runs += 1);
    Ok(previous + 1)
}

#[elwindui::store]
mod cycle_store {
    use super::{AsyncComputed, count_run};

    pub struct CycleStore {
        #[async_computed(expr = count_run(previous))]
        loaded: i32,

        #[computed(expr = if let AsyncComputed::Ready(value) = loaded { value } else { 0 })]
        previous: i32,
    }
}

#[test]
fn an_async_field_does_not_rerun_itself_through_a_computed_field() {
    let _jobs = install_executor();
    let store = CycleStore::instance();
    assert_eq!((store.previous(), RUNS.with_borrow(|runs| *runs)), (1, 1));
}
