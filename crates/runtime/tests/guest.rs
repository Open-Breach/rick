//! A copy of the runtime that is a guest in Rick's process. A test binary
//! of its own, since the choice holds for the whole process.

use std::sync::atomic::{AtomicUsize, Ordering};

use runtime::{Guest, Pool};

static BLOCKING: AtomicUsize = AtomicUsize::new(0);
static COMPUTE: AtomicUsize = AtomicUsize::new(0);

/// A host's pool, counting what it is given.
fn pool(count: &'static AtomicUsize) -> Pool {
    Box::new(|work| {
        count.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(work);
    })
}

fn guest() -> Guest {
    Guest {
        thread_name: "guest",
        blocking: pool(&BLOCKING),
        compute: pool(&COMPUTE),
    }
}

#[test]
fn a_guest_has_one_thread_and_works_on_the_hosts_pools() {
    assert!(runtime::be_a_guest(guest()));
    assert!(!runtime::be_a_guest(guest()), "once");

    let name = |thread: &std::thread::Thread| thread.name().map(ToOwned::to_owned);
    let threads: Vec<_> = (0..8)
        .map(|_| runtime::handle().spawn(async move { name(&std::thread::current()) }))
        .collect();
    for thread in threads {
        let thread = runtime::block_on(thread).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(thread.as_deref(), Some("guest"));
    }
    assert_eq!(runtime::handle().metrics().num_workers(), 1);

    assert_eq!(runtime::block_on(runtime::blocking(|| 7)), Ok(7));
    assert_eq!(BLOCKING.load(Ordering::SeqCst), 1);
    assert_eq!(runtime::block_on(runtime::compute::run(|| 8)), 8);
    assert_eq!(COMPUTE.load(Ordering::SeqCst), 1);
}
