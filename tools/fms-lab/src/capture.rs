//! Durable receiver-side admission capture for the development MSB.
use fms_adapters::ingress::{MAX_BYTES, MAX_ROWS, Observation, Operation};
use jiff::Timestamp;
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
    sync::Mutex,
};
use uuid::Uuid;

pub(crate) struct Recorder(Mutex<Option<Capture>>);
struct Capture {
    file: File,
    count: usize,
    bytes: usize,
}

impl Recorder {
    pub(crate) fn create(path: &Path) -> io::Result<Self> {
        let mut options = File::options();
        options.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Ok(Self(Mutex::new(Some(Capture { file: options.open(path)?, count: 0, bytes: 0 }))))
    }

    pub(crate) fn record(&self, order_reference: Uuid, resource: String, operation: Operation) -> io::Result<()> {
        let mut slot = self.0.lock().map_err(|_| io::Error::other("capture unavailable"))?;
        // A short write may leave an uncommitted row. Close the capture on any failure.
        let mut capture = slot.take().ok_or_else(|| io::Error::other("capture closed"))?;
        let row = Observation { version: 1, order_reference, resource, operation, received_at: Timestamp::now() };
        let mut line = serde_json::to_vec(&row)?;
        line.push(b'\n');
        if capture.count >= MAX_ROWS || capture.bytes + line.len() > MAX_BYTES {
            return Err(io::Error::other("capture limit reached"));
        }
        capture.file.write_all(&line)?;
        capture.file.sync_data()?;
        capture.count += 1;
        capture.bytes += line.len();
        *slot = Some(capture);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_error_closes_the_capture() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("capture");
        File::create_new(&path)?;
        let recorder = Recorder(Mutex::new(Some(Capture { file: File::open(&path)?, count: 0, bytes: 0 })));
        for _ in 0..2 {
            assert!(recorder.record(Uuid::new_v4(), "C1137355923".into(), Operation::Release {}).is_err());
        }
        assert!(recorder.0.lock().is_ok_and(|slot| slot.is_none()));
        assert_eq!(std::fs::read(path)?, b"");
        Ok(())
    }
}
