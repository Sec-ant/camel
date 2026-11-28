use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    future::{poll_fn, ready},
    task::Poll,
    time::Duration,
};

use camel_project::{
    ApiKey, Error, Service,
    audit::audit,
    host::{Event, Host, HostError, HttpRequest, HttpResponse, WriteMode},
};
use futures::executor::block_on;
use serde_json::json;

struct AuditHost {
    files: BTreeMap<String, Vec<u8>>,
    replies: RefCell<VecDeque<Result<HttpResponse, HostError>>>,
    cancelled: Cell<bool>,
    concurrent: bool,
}

impl Host for AuditHost {
    fn read(&self, path: &str) -> impl Future<Output = Result<Option<Vec<u8>>, HostError>> {
        ready(Ok(self.files.get(path).cloned()))
    }

    fn revision(&self, _: &str) -> impl Future<Output = Result<Option<String>, HostError>> {
        ready(Ok(None))
    }

    fn write(
        &self,
        _: &str,
        _: &[u8],
        _: WriteMode,
    ) -> impl Future<Output = Result<(), HostError>> {
        ready(Ok(()))
    }

    fn append(&self, _: &str, _: &[u8]) -> impl Future<Output = Result<(), HostError>> {
        ready(Ok(()))
    }

    fn remove(&self, _: &str) -> impl Future<Output = Result<(), HostError>> {
        ready(Ok(()))
    }

    async fn http(&self, _: HttpRequest) -> Result<HttpResponse, HostError> {
        let result = self.replies.borrow_mut().pop_front().expect("mock reply");
        if self.concurrent {
            // Let another request start before either server response arrives.
            let mut first_poll = true;
            poll_fn(|context| {
                if std::mem::take(&mut first_poll) {
                    context.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
        }
        if matches!(result, Err(HostError::Cancelled)) {
            self.cancelled.set(true);
        }
        result
    }

    fn sleep(&self, _: Duration) -> impl Future<Output = ()> {
        ready(())
    }

    fn now_ms(&self) -> u64 {
        0
    }

    fn report(&self, _: Event) {}

    fn cancelled(&self) -> bool {
        self.cancelled.get()
    }

    fn locate(&self, path: &str) -> String {
        path.to_owned()
    }
}

fn fixture(
    pages: usize,
    replies: impl Into<VecDeque<Result<HttpResponse, HostError>>>,
    concurrent: bool,
) -> (AuditHost, Service) {
    let bounds = json!({"x": 1, "y": 1, "width": 10, "height": 10});
    let record = serde_json::to_vec(&json!({
        "source": "@0:test",
        "page": {"width": 20, "height": 20, "regions": [{
            "block": {"id": 1, "text": "Hello", "bounds": bounds, "words": []},
            "bubble": {"bounds": bounds, "interior": [], "erase": [], "background": [255, 255, 255]},
            "translation": "你好"
        }]}
    }))
    .unwrap();
    let names: Vec<_> = (1..=pages).map(|i| format!("{i:05}.json")).collect();
    let mut files = BTreeMap::from([("index.json".into(), serde_json::to_vec(&names).unwrap())]);
    files.extend(names.into_iter().map(|name| (name, record.clone())));
    let host = AuditHost {
        files,
        replies: RefCell::new(replies.into()),
        cancelled: Cell::new(false),
        concurrent,
    };
    let service = Service {
        base_url: "http://127.0.0.1:1/v1".into(),
        model: "test".into(),
        fallback_model: None,
        target_language: "zh-CN".into(),
        text_only: true,
        prompt: None,
        request_options: BTreeMap::new(),
        variables: BTreeMap::new(),
        api_key: Ok(ApiKey::new("test")),
    };
    (host, service)
}

#[test]
fn cancellation_ends_an_audit_with_an_earlier_group_failure() {
    let invalid = HttpResponse {
        status: 200,
        headers: vec![],
        body: br#"{"choices":[{"finish_reason":"stop","message":{"content":"{}"}}]}"#.to_vec(),
    };
    let (host, service) = fixture(
        5,
        [Ok(invalid.clone()), Ok(invalid), Err(HostError::Cancelled)],
        false,
    );
    assert!(matches!(
        block_on(audit(&host, &service, 1, &[])),
        Err(Error::Cancelled)
    ));
}

#[test]
fn long_server_wait_stops_new_group_requests_and_in_flight_retries() {
    let unavailable = |wait: &str| HttpResponse {
        status: 503,
        headers: vec![("Retry-After".into(), wait.into())],
        body: vec![],
    };
    let (host, mut service) = fixture(9, [Ok(unavailable("45")), Ok(unavailable("0"))], true);
    service.fallback_model = Some("backup".into());
    let error = block_on(audit(&host, &service, 2, &[])).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("temporarily unavailable"), "{message}");
    assert!(message.contains("Retry-After: 45"), "{message}");
    assert!(host.replies.borrow().is_empty());
}
