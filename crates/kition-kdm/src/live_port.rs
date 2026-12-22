// Copied from kition-sdk crates/kition-kdm/src/live_port.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Route a live operation through a kit's existing synchronous KDM state port. That port knows
//! which KDM state is active, flushes its buffered edits, and follows imports in its own view.
//! The ticket lives only for this call on this thread. Stored or received KDM bytes can never
//! select a live operation. A nested call restores its caller's ticket, including on unwind.

use std::cell::RefCell;
use std::collections::BTreeSet;

use crate::{KdmError, KdmState, ObjectId, Result, Tx, Version};

pub type LiveRepair = Box<dyn Fn(&mut Tx<'_>) -> Result<()>>;

pub enum LiveRequest {
    Start(u64),
    Export,
    TouchedObjects(Vec<Vec<u8>>),
    /// At most so many of the stored values the schema does not allow ([`KdmState::invalid_values`],
    /// as JSON).
    InvalidValues(usize),
    Accept(u64, Vec<u8>),
    Receive(u64, Vec<u8>, Option<LiveRepair>),
}

struct Call {
    ticket: Version,
    request: Option<LiveRequest>,
}

thread_local! { static CALL: RefCell<Option<Call>> = const { RefCell::new(None) }; }

struct Restore(Option<Call>);

impl Drop for Restore {
    fn drop(&mut self) {
        CALL.replace(self.0.take());
    }
}

impl LiveRequest {
    /// Whether the request only reads: it goes through the kit's export.
    fn reads(&self) -> bool {
        matches!(self, Self::Export | Self::TouchedObjects(_) | Self::InvalidValues(_))
    }

    /// Routes exports and object inspection through the kit's export, and live writes through import, with a one-use
    /// ticket. The port's own return value includes any damage its view computed.
    pub fn through<T, E>(
        self,
        port: impl FnOnce(&[u8]) -> std::result::Result<T, E>,
        unsupported: impl FnOnce(&str) -> E,
    ) -> std::result::Result<T, E> {
        let ticket = Version::ticket();
        let bytes = ticket.encode();
        let _restore = Restore(CALL.replace(Some(Call { ticket, request: Some(self) })));
        let result = port(&bytes)?;
        if CALL.with_borrow(|call| call.as_ref().is_some_and(|c| c.request.is_some())) {
            return Err(unsupported("the kit did not forward the live request to its KDM state"));
        }
        Ok(result)
    }

    pub(crate) fn exporting(version: &Version) -> Option<Self> {
        CALL.with_borrow_mut(|call| match call {
            Some(c) if &c.ticket == version && c.request.as_ref().is_some_and(Self::reads) => c.request.take(),
            _ => None,
        })
    }

    #[doc(hidden)]
    pub fn from_import(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 24 {
            return None;
        }
        CALL.with_borrow_mut(|call| {
            let call = call.as_mut()?;
            if call.ticket.encode() == bytes && !call.request.as_ref().is_some_and(Self::reads) { call.request.take() } else { None }
        })
    }

    /// Performs a routed import on the active KDM state, with the kit session's validation when
    /// available. Hand-written ports supply their batch validation with the request.
    pub fn apply(self, kdm_state: &mut KdmState, validate: impl FnMut(&mut Tx<'_>, &BTreeSet<ObjectId>) -> Result<()>) -> Result<BTreeSet<ObjectId>> {
        match self {
            Self::Start(seq) => kdm_state.start_live(seq).map(|()| BTreeSet::new()),
            Self::Accept(seq, bytes) => kdm_state.accept_live(seq, &bytes).map(|()| BTreeSet::new()),
            Self::Receive(seq, bytes, Some(repair)) => kdm_state.receive_live_repaired(seq, &bytes, |tx, _| repair(tx)),
            Self::Receive(seq, bytes, None) => kdm_state.receive_live_repaired(seq, &bytes, validate),
            Self::Export | Self::TouchedObjects(_) | Self::InvalidValues(_) => Err(KdmError::Encoding("a live export needs the read port".into())),
        }
    }
}
