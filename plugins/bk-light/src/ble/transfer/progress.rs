use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct SlotProgress(Arc<Mutex<Option<UploadState>>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadState {
    pub slot: u8,
    pub sent: usize,
    pub total: usize,
    pub waiting: bool,
}

impl SlotProgress {
    pub fn current(&self) -> Option<UploadState> {
        *self.0.lock().unwrap()
    }

    pub(super) fn begin(&self, slot: u8, total: usize) {
        *self.0.lock().unwrap() = Some(UploadState {
            slot,
            total,
            sent: 0,
            waiting: false,
        });
    }
    pub(super) fn advance(&self, len: usize) {
        if let Some(current) = self.0.lock().unwrap().as_mut() {
            current.sent += len;
        }
    }
    pub(super) fn waiting(&self, waiting: bool) {
        if let Some(current) = self.0.lock().unwrap().as_mut() {
            current.waiting = waiting;
        }
    }
    pub(super) fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}
