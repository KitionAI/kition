//! The store lock of the active workspace (`.kition/data/store.lock`, kition-document-store's
//! [`StoreLock`]): one Kition writes a workspace's document data, another opens it read-only and the
//! app tells the person why. Opening it moves an older Kition's `.kition/docs/` into place first.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use kition_document_store::StoreLock;
use kition_document_store::lock::HEARTBEAT;
use serde_json::Value;

type Listener = Box<dyn Fn(Value) + Send + Sync>;

/// The store lock of the active workspace, kept alive by a heartbeat thread.
#[derive(Default)]
pub struct StoreLocks {
    current: Mutex<Option<Arc<StoreLock>>>,
    listener: Mutex<Option<Listener>>,
    started: Mutex<bool>,
}

impl StoreLocks {
    /// Calls `listener` with the new status whenever this Kition's access to
    /// the store changes (it took the lock over, or lost it).
    pub fn on_change(&self, listener: impl Fn(Value) + Send + Sync + 'static) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(listener));
    }

    /// The lock of `root`'s store, opened (and the previous workspace's
    /// released) when the workspace changed.
    pub fn lock_for(self: &Arc<Self>, root: &Path) -> Arc<StoreLock> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(lock) = current.as_ref().filter(|lock| lock.root() == root) {
            return lock.clone();
        }
        if let Some(previous) = current.take() {
            previous.release();
        }
        let lock = Arc::new(StoreLock::open(root));
        *current = Some(lock.clone());
        drop(current);
        self.start_heartbeat();
        lock
    }

    fn start_heartbeat(self: &Arc<Self>) {
        let mut started = self.started.lock().unwrap_or_else(PoisonError::into_inner);
        if *started {
            return;
        }
        *started = true;
        let locks = Arc::downgrade(self);
        let spawned = std::thread::Builder::new()
            .name("kition-store-lock".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(HEARTBEAT);
                    let Some(locks) = locks.upgrade() else {
                        return;
                    };
                    locks.beat();
                }
            });
        if spawned.is_err() {
            *started = false;
        }
    }

    /// Keeps the lock alive. A lock that is released meanwhile is not touched again: its file would
    /// be there anew, and keep the next one who opens the workspace from writing.
    fn beat(&self) {
        let changed = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|lock| lock.refresh())
            .map(|lock| lock.status());
        if let Some(status) = changed
            && let Some(listener) = self
                .listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
        {
            listener(status);
        }
    }

    /// Releases the active workspace's lock (its window closes, or shows another workspace).
    pub fn release(&self) {
        if let Some(lock) = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            lock.release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("workspace");
        fs::create_dir_all(&root).unwrap_or_else(|err| panic!("{err}"));
        (temp, root)
    }

    fn lock_file(root: &Path) -> PathBuf {
        root.join(".kition/data").join("store.lock")
    }

    #[test]
    fn takes_over_the_lock_of_a_process_that_ended() {
        let (_temp, root) = workspace();
        let first = StoreLock::open(&root);
        assert!(first.is_writer());
        // A Kition of this host that is no longer running (a pid that cannot exist).
        let bytes = fs::read(lock_file(&root)).unwrap_or_default();
        let mut record: Value =
            serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{err}"));
        assert!(record["instance"].is_string() && record["pid"].is_u64());
        record["instance"] = "ended".into();
        record["pid"] = (u32::MAX - 1).into();
        let bytes = serde_json::to_vec(&record).unwrap_or_default();
        fs::write(lock_file(&root), bytes).unwrap_or_else(|err| panic!("{err}"));
        let second = StoreLock::open(&root);
        if cfg!(unix) {
            assert!(second.is_writer());
        }
        // Observe the loss of ownership even when the other process's lock must
        // expire by heartbeat. Recovery below must start from a read-only state.
        assert!(first.refresh());
        assert!(!first.is_writer());
        // A damaged lock file is taken over too.
        fs::write(lock_file(&root), b"garbage").unwrap_or_else(|err| panic!("{err}"));
        assert!(first.refresh());
        assert!(first.is_writer());
    }

    #[test]
    fn follows_the_active_workspace() {
        let (_temp, root) = workspace();
        let (_temp2, other) = workspace();
        let locks = Arc::new(StoreLocks::default());
        let lock = locks.lock_for(&root);
        assert!(lock.is_writer());
        assert!(Arc::ptr_eq(&lock, &locks.lock_for(&root)));
        let moved = locks.lock_for(&other);
        assert!(moved.is_writer());
        assert!(
            !lock_file(&root).exists(),
            "the previous workspace's lock is released"
        );
        locks.release();
        assert!(!lock_file(&other).exists());
    }

    #[test]
    fn a_released_lock_is_not_touched_again() {
        let (_temp, root) = workspace();
        let locks = Arc::new(StoreLocks::default());
        let ends = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !ends.load(std::sync::atomic::Ordering::Relaxed) {
                    locks.beat();
                }
            });
            for _ in 0..300 {
                assert!(locks.lock_for(&root).is_writer());
                locks.release();
                let left = lock_file(&root).exists();
                if left {
                    ends.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                assert!(!left, "the heartbeat took the lock again");
            }
            ends.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }
}
