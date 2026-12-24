//! Checkpoint the commissioned model and the exact ordered engine inputs at each decision tick.
use super::Result;
use crate::intake::{MAX_BYTES, MAX_ROWS};
use fms_adapters::feeder_export::Row;
use serde_json::{Map, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub(super) struct Capture {
    path: PathBuf,
    document: Vec<u8>,
    pub(super) rows: usize,
    created: bool,
}

impl Capture {
    pub(super) fn new(path: PathBuf, model: &Map<String, Value>) -> Result<Self> {
        let mut document = serde_json::to_vec(model)?;
        if document.pop() != Some(b'}') {
            return Err("expected a feeder manifest object".into());
        }
        document.extend_from_slice(br#","rows":["#);
        Ok(Self { path, document, rows: 0, created: false })
    }

    /// A copy of a journal that stands elsewhere: rebuilt at every start, so it replaces the last.
    pub(super) fn derived(path: PathBuf, model: &Map<String, Value>) -> Result<Self> {
        Ok(Self { created: true, ..Self::new(path, model)? })
    }

    pub(super) fn append(&mut self, row: &Row) -> Result<()> {
        let bytes = serde_json::to_vec(row)?;
        if self.rows == MAX_ROWS || self.document.len() + bytes.len() + 3 > MAX_BYTES as usize {
            return Err("capture reached its replay limit (10000 rows or 8 MiB); start a new session".into());
        }
        if self.rows > 0 {
            self.document.push(b',');
        }
        self.document.extend_from_slice(&bytes);
        self.rows += 1;
        Ok(())
    }

    pub(super) fn checkpoint(&mut self) -> Result<()> {
        let parent = self.path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&self.document)?;
        tmp.write_all(b"]}")?;
        tmp.as_file().sync_all()?;
        if self.created {
            tmp.persist(&self.path)?;
        } else {
            tmp.persist_noclobber(&self.path)?;
            self.created = true;
        }
        Ok(())
    }
}
