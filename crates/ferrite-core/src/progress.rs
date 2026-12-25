use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Scanning,
    Transferring,
    Done,
    Failed,
    Cancelled,
}

/// Compteurs partagés entre un transfert (n'importe quel thread) et l'UI.
/// Tout est atomique : l'UI lit 60 fois par seconde sans jamais bloquer la copie.
#[derive(Debug, Default)]
pub struct Progress {
    pub total_bytes: AtomicU64,
    pub done_bytes: AtomicU64,
    pub total_files: AtomicU64,
    pub done_files: AtomicU64,
    pub skipped_files: AtomicU64,
    cancelled: AtomicBool,
    phase: AtomicU8,
    current: Mutex<String>,
    errors: Mutex<Vec<String>>,
}

impl Progress {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_total(&self, files: u64, bytes: u64) {
        self.total_files.fetch_add(files, Relaxed);
        self.total_bytes.fetch_add(bytes, Relaxed);
    }

    pub fn add_bytes(&self, n: u64) {
        self.done_bytes.fetch_add(n, Relaxed);
    }

    /// Retire les octets comptés par une tentative abandonnée (relance depuis zéro).
    pub fn sub_bytes(&self, n: u64) {
        let mut cur = self.done_bytes.load(Relaxed);
        while let Err(v) = self.done_bytes.compare_exchange_weak(cur, cur.saturating_sub(n), Relaxed, Relaxed) {
            cur = v;
        }
    }

    pub fn file_done(&self) {
        self.done_files.fetch_add(1, Relaxed);
    }

    pub fn file_skipped(&self, bytes: u64) {
        self.skipped_files.fetch_add(1, Relaxed);
        self.done_files.fetch_add(1, Relaxed);
        self.done_bytes.fetch_add(bytes, Relaxed);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }

    pub fn set_phase(&self, p: Phase) {
        self.phase.store(p as u8, Relaxed);
    }

    pub fn phase(&self) -> Phase {
        match self.phase.load(Relaxed) {
            0 => Phase::Scanning,
            1 => Phase::Transferring,
            2 => Phase::Done,
            3 => Phase::Failed,
            _ => Phase::Cancelled,
        }
    }

    pub fn set_current(&self, s: impl Into<String>) {
        if let Ok(mut c) = self.current.lock() {
            *c = s.into();
        }
    }

    pub fn current(&self) -> String {
        self.current.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub fn error(&self, e: impl Into<String>) {
        if let Ok(mut v) = self.errors.lock()
            && v.len() < 10_000
        {
            v.push(e.into());
        }
    }

    pub fn errors(&self) -> Vec<String> {
        self.errors.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn error_count(&self) -> usize {
        self.errors.lock().map(|v| v.len()).unwrap_or(0)
    }

    /// Marque la fin du travail selon son résultat.
    pub fn finish(&self, ok: bool) {
        if self.is_cancelled() {
            self.set_phase(Phase::Cancelled);
        } else if ok && self.error_count() == 0 {
            self.set_phase(Phase::Done);
        } else {
            self.set_phase(Phase::Failed);
        }
    }

    pub fn is_finished(&self) -> bool {
        matches!(self.phase(), Phase::Done | Phase::Failed | Phase::Cancelled)
    }
}
