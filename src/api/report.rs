//! Row-level diagnostics for display only. Page and transport failures still abort the read.
use crate::{Error, Result};
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// A view for display, never a snapshot authorizing edits. Counts cover the requested pages only.
#[derive(Debug, Default)]
pub struct ReadReport<T> {
    /// Successfully decoded data in service order.
    pub value: T,
    /// Number of discarded rows, including unavailable track placeholders.
    pub skipped: usize,
    /// First failed field or row kind, without service data.
    pub first_issue: Option<&'static str>,
    /// Failure fetching optional playlist suggestions or related lists.
    pub extras_error: Option<Error>,
}

// Continuation parsers are owned by the pager. Share diagnostics only within one report.
#[derive(Clone)]
pub(super) enum Reading {
    Normal,
    Snapshot,
    Report(Arc<Mutex<ReadReport<()>>>),
}

impl Reading {
    pub(super) fn report() -> Self {
        Self::Report(Default::default())
    }

    pub(super) fn finish<T>(self, value: T) -> Result<ReadReport<T>> {
        let Self::Report(report) = self else {
            unreachable!()
        };
        let state = std::mem::take(&mut *report.lock().map_err(|_| Error::Format("read report"))?);
        Ok(ReadReport {
            value,
            skipped: state.skipped,
            first_issue: state.first_issue,
            extras_error: state.extras_error,
        })
    }

    pub(super) fn extras_failed(&self, error: Error) -> Result<()> {
        let Self::Report(report) = self else {
            return Err(error);
        };
        report
            .lock()
            .map_err(|_| Error::Format("read report"))?
            .extras_error = Some(error);
        Ok(())
    }

    pub(super) fn row<T>(&self, item: Result<T>) -> Result<Option<T>> {
        if let (Self::Report(_), Err(Error::Format(field))) = (self, &item) {
            self.skip(field);
            return Ok(None);
        }
        item.map(Some)
    }

    pub(super) fn skip(&self, field: &'static str) {
        if let Self::Report(report) = self
            && let Ok(mut state) = report.lock()
        {
            state.skipped += 1;
            state.first_issue.get_or_insert(field);
        }
    }

    pub(super) fn rows<T>(
        &self,
        rows: &[Value],
        parse: impl Fn(&[Value]) -> Result<Vec<T>>,
    ) -> Result<Vec<T>> {
        // Only isolate individual rows when the ordinary page parser lost data.
        match parse(rows) {
            Ok(items) if matches!(self, Self::Report(_)) => {
                let count = rows
                    .iter()
                    .filter(|row| row.get("continuationItemRenderer").is_none())
                    .count();
                for _ in items.len()..count {
                    self.skip("unavailable row");
                }
                return Ok(items);
            }
            Err(Error::Format(_)) if matches!(self, Self::Report(_)) => {}
            result => return result,
        }
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            if row.get("continuationItemRenderer").is_some() {
                continue;
            }
            if let Some(decoded) = self.row(parse(std::slice::from_ref(row)))? {
                if decoded.is_empty() {
                    self.skip("unavailable row");
                }
                items.extend(decoded);
            }
        }
        Ok(items)
    }
}

#[test]
fn poisoned_diagnostics_cannot_return_a_successful_report() {
    let mode = Reading::report();
    let Reading::Report(state) = &mode else {
        unreachable!()
    };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = state.lock().unwrap();
        panic!("interrupted report");
    }));
    mode.skip("row");
    assert!(matches!(mode.finish(()), Err(Error::Format("read report"))));
}
