//! Revision-checked page writes during translation.

use crate::{
    Record,
    error::Error,
    host::{Event, Host, HostError, WriteMode},
    store::{load, parse, save},
};

/// Saves a page unless another writer, such as the web workbench, replaced
/// the record after it was read. Human edits win: the conflict is reported
/// with `skipped`, what happens to this run's change, and `false` is returned.
pub(super) async fn save_unless_changed(
    host: &impl Host,
    name: &str,
    record: &Record,
    revision: &str,
    skipped: &str,
) -> Result<bool, Error> {
    match save(
        host,
        name,
        record,
        WriteMode::ReplaceIfRevision(revision.into()),
    )
    .await
    {
        Ok(()) => {
            host.report(Event::PageSaved { page: name.into() });
            Ok(true)
        }
        Err(Error::Host(HostError::Conflict(_))) => {
            host.report(Event::Warning {
                page: None,
                message: format!(
                    "{} changed during translation; kept the other change, {skipped}",
                    host.locate(name)
                ),
            });
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Reads a page record, applies `change` and saves it unless another writer
/// replaced it meanwhile. `change` returns whether it changed anything.
/// Returns whether the record was saved.
pub(super) async fn update_record(
    host: &impl Host,
    name: &str,
    change: impl FnOnce(&mut Record) -> bool,
) -> Result<bool, Error> {
    let (revision, bytes) = load(host, name).await?;
    let mut record: Record = parse(host, name, &bytes)?;
    if !change(&mut record) {
        return Ok(false);
    }
    save_unless_changed(host, name, &record, &revision, "skipped updating it").await
}

#[cfg(test)]
#[expect(
    clippy::unused_async_trait_impl,
    reason = "the in-memory host answers without waiting"
)]
mod tests {
    use std::{cell::RefCell, collections::BTreeMap, time::Duration};

    use futures::executor::block_on;

    use super::*;
    use crate::{
        Issue,
        host::{HttpRequest, HttpResponse},
    };

    /// Project files in memory; each write bumps the file's revision.
    #[derive(Default)]
    struct Memory {
        files: RefCell<BTreeMap<String, (u64, Vec<u8>)>>,
        events: RefCell<Vec<Event>>,
    }

    impl Memory {
        fn put(&self, path: &str, bytes: &[u8]) {
            let mut files = self.files.borrow_mut();
            let revision = files.get(path).map_or(0, |(revision, _)| revision + 1);
            files.insert(path.into(), (revision, bytes.to_vec()));
        }
    }

    impl Host for Memory {
        async fn read(&self, path: &str) -> Result<Option<Vec<u8>>, HostError> {
            Ok(self
                .files
                .borrow()
                .get(path)
                .map(|(_, bytes)| bytes.clone()))
        }
        async fn revision(&self, path: &str) -> Result<Option<String>, HostError> {
            Ok(self
                .files
                .borrow()
                .get(path)
                .map(|(revision, _)| revision.to_string()))
        }
        async fn write(&self, path: &str, bytes: &[u8], mode: WriteMode) -> Result<(), HostError> {
            let current = self.revision(path).await?;
            let allowed = match mode {
                WriteMode::CreateNew => current.is_none(),
                WriteMode::Replace => true,
                WriteMode::ReplaceIfRevision(expected) => current == Some(expected),
            };
            if !allowed {
                return Err(HostError::Conflict(path.into()));
            }
            self.put(path, bytes);
            Ok(())
        }
        async fn append(&self, _: &str, _: &[u8]) -> Result<(), HostError> {
            Ok(())
        }
        async fn remove(&self, path: &str) -> Result<(), HostError> {
            self.files.borrow_mut().remove(path);
            Ok(())
        }
        async fn http(&self, _: HttpRequest) -> Result<HttpResponse, HostError> {
            unreachable!("no requests")
        }
        async fn sleep(&self, _: Duration) {}
        fn now_ms(&self) -> u64 {
            0
        }
        fn report(&self, event: Event) {
            self.events.borrow_mut().push(event);
        }
        fn cancelled(&self) -> bool {
            false
        }
        fn locate(&self, path: &str) -> String {
            path.into()
        }
    }

    #[test]
    fn record_updates_skip_a_record_changed_by_another_writer() {
        let host = Memory::default();
        let record = br#"{"source":"@0:x","page":{"width":1,"height":1,"regions":[]}}"#;
        host.put("00001.json", record);
        let saved = block_on(update_record(&host, "00001.json", |record| {
            // Another writer, such as the workbench, saves the page meanwhile.
            host.put("00001.json", b"edited");
            record.issues.push(Issue::ContentFilterContext);
            true
        }))
        .unwrap();
        assert!(!saved);
        assert_eq!(host.files.borrow()["00001.json"].1, b"edited");
        assert!(matches!(
            host.events.borrow().as_slice(),
            [Event::Warning { .. }]
        ));

        host.put("00002.json", record);
        assert!(
            block_on(update_record(&host, "00002.json", |record| {
                record.issues.push(Issue::ContentFilterContext);
                true
            }))
            .unwrap()
        );
    }
}
