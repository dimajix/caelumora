//! What the services open: after all are made, in their order, until one fails.

#![expect(clippy::expect_used, reason = "test code: the helpers of an integration test")]

mod common;

use async_trait::async_trait;
use caelumora_microkernel::{MicrokernelBuilder, Opens, Provided, ServiceDecl, WiredMicrokernel};
use common::{Brings, SERVICES};
use std::error::Error;
use std::mem;
use std::sync::{Arc, Mutex};

/// What happened, in order.
#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Log {
    /// Notes that `service` was `done`.
    fn note(&self, service: &str, done: &str) {
        self.0.lock().expect("no test panics noting").push(format!("{service} {done}"));
    }

    /// What was noted since it was last taken.
    fn taken(&self) -> Vec<String> {
        mem::take(&mut *self.0.lock().expect("no test panics noting"))
    }
}

/// What the service of the name opens: it notes so, and fails where it is to.
struct Noting {
    log: Arc<Log>,
    service: &'static str,
    fails: bool,
}

#[async_trait]
impl Opens for Noting {
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>> {
        self.log.note(self.service, "opened");
        match self.fails {
            true => Err("out of reach".into()),
            false => Ok(()),
        }
    }
}

/// The services `shop`, which uses the `u8` of `store`, and `store`, registered in this order. Both
/// note in `log` that they are made and opened; `store` fails to open where `fails`.
fn wired(log: &Arc<Log>, fails: bool) -> WiredMicrokernel {
    let declared = |service: &'static str, fails: bool| {
        let log = Arc::clone(log);
        ServiceDecl::new(service, move |_| {
            log.note(service, "made");
            let opening = Arc::new(Noting { log: Arc::clone(&log), service, fails });
            Ok(Provided::new().with(Arc::new(1_u8)).opens(opening))
        })
    };
    let services = || {
        vec![
            declared("shop", false).uses::<u8>(),
            declared("store", fails).provides::<u8>(SERVICES),
        ]
    };
    let town = Brings("town", services);
    MicrokernelBuilder::new().platform(&town).build().expect("the composition is right")
}

#[tokio::test]
async fn what_the_services_open_is_opened_in_their_order_once_all_are_made() {
    let log = Arc::new(Log::default());
    let wired = wired(&log, false);
    assert_eq!(log.taken(), ["store made", "shop made"], "nothing is opened by the build");
    wired.open().await.unwrap();
    assert_eq!(log.taken(), ["store opened", "shop opened"], "the used before the user");
}

#[tokio::test]
async fn the_first_that_fails_to_open_ends_the_opening() {
    let log = Arc::new(Log::default());
    let wired = wired(&log, true);
    log.taken();
    let error = wired.open().await.map(drop).unwrap_err();
    assert_eq!(error.to_string(), "the service store cannot be opened", "named by its service");
    assert_eq!(error.source().unwrap().to_string(), "out of reach", "its cause is kept");
    assert_eq!(log.taken(), ["store opened"], "nothing after it");
}

#[tokio::test]
async fn a_service_that_provides_nothing_is_made_and_opened() {
    let log = Arc::new(Log::default());
    let services = {
        let log = Arc::clone(&log);
        move || {
            let log = Arc::clone(&log);
            vec![ServiceDecl::new("watch", move |_| {
                log.note("watch", "made");
                let opening = Noting { log: Arc::clone(&log), service: "watch", fails: false };
                Ok(Provided::new().opens(Arc::new(opening)))
            })]
        }
    };
    let town = Brings("town", services);
    let wired = MicrokernelBuilder::new().platform(&town).build().unwrap();
    wired.open().await.unwrap();
    assert_eq!(log.taken(), ["watch made", "watch opened"], "used by nobody, made all the same");
}
