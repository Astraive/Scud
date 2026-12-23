//! What happened to one operation, in order.
//!
//! `docs/decisions/scud-txn-001.md` has the contract. An event is only evidence once the
//! [`Receipt`] that holds it was written to the disk and read back. Messages on the screen and the
//! status of a command are none.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    BackendId, EnvironmentId, Generation, OutcomeState, PlanId, Receipt, RequestId, Timestamp,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransactionState {
    /// Exactly this plan is to be carried out.
    Planned,
    /// The backend has checked every file, and the plan still is the current one. From here on
    /// the native package manager may have been started.
    Verified,
    /// The native package manager has reported back, whatever it said.
    Applied,
    /// Scud has compared the installed packages with the ones before and with the plan.
    Reconciled,
    /// It is known how it ended, and nothing is left to do.
    Finalized,
    /// The environment is not as planned. Somebody has to look at it.
    RepairRequired,
}

impl TransactionState {
    /// Whether this may be the next state after `before`.
    fn follows(self, before: Option<Self>) -> bool {
        match before {
            None => self == Self::Planned,
            // Nothing had to change, so nothing was started.
            Some(Self::Planned) => matches!(self, Self::Verified | Self::Finalized),
            // Nobody saw the end of the native package manager.
            Some(Self::Verified) => matches!(self, Self::Applied | Self::Reconciled),
            // The backend itself can vouch that it was stopped before any change.
            Some(Self::Applied) => matches!(self, Self::Reconciled | Self::Finalized),
            Some(Self::Reconciled) => matches!(self, Self::Finalized | Self::RepairRequired),
            Some(Self::Finalized | Self::RepairRequired) => false,
        }
    }
}

impl fmt::Display for TransactionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Planned => "planned",
            Self::Verified => "verified",
            Self::Applied => "applied",
            Self::Reconciled => "reconciled",
            Self::Finalized => "finalized",
            Self::RepairRequired => "repair required",
        })
    }
}

/// Whoever is responsible for a state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Authority {
    User { uid: u32 },
    Backend { id: BackendId },
    Scud { revision: String },
}

impl fmt::Display for Authority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User { uid } => write!(f, "user {uid}"),
            Self::Backend { id } => write!(f, "{id}"),
            Self::Scud { revision } => write!(f, "Scud {revision}"),
        }
    }
}

/// One state of one operation in one environment. It names all of them itself, so an event that
/// belongs to something else is found, however it got here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Event {
    pub transaction_id: String,
    /// One request can have a transaction in each of several environments.
    pub request_id: RequestId,
    pub environment_id: EnvironmentId,
    pub generation: Option<Generation>,
    /// The digest of the plan with everything that it depends on.
    pub plan: PlanId,
    /// Counts from 1 without a gap.
    pub ordinal: u32,
    pub state: TransactionState,
    pub at: Timestamp,
    pub authority: Authority,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    #[error("an operation cannot be {next} after it was {}", .last.map_or("nothing".to_owned(), |last| last.to_string()))]
    Order {
        last: Option<TransactionState>,
        next: TransactionState,
    },
    #[error("event {found} is at place {expected}")]
    Ordinal { expected: u32, found: u32 },
    #[error("event {ordinal} belongs to another {what}")]
    Foreign { ordinal: u32, what: &'static str },
    #[error("the last event does not fit to what the record says about the outcome")]
    Outcome,
}

impl Receipt {
    /// Starts the history of a recorded operation.
    pub fn begin(
        &mut self,
        request_id: RequestId,
        at: Timestamp,
        authority: Authority,
    ) -> Result<(), HistoryError> {
        self.push(request_id, TransactionState::Planned, at, authority)
    }

    /// Adds the next state. A record from before there was a history stays without one, because
    /// nobody knows any more what it would have been.
    pub fn advance(
        &mut self,
        state: TransactionState,
        at: Timestamp,
        authority: Authority,
    ) -> Result<(), HistoryError> {
        match self.request_id().cloned() {
            Some(request_id) => self.push(request_id, state, at, authority),
            None => Ok(()),
        }
    }

    fn push(
        &mut self,
        request_id: RequestId,
        state: TransactionState,
        at: Timestamp,
        authority: Authority,
    ) -> Result<(), HistoryError> {
        let last = self.events.last();
        let ordinal = last.map_or(1, |last| last.ordinal + 1);
        let last = last.map(|last| last.state);
        if !state.follows(last) {
            return Err(HistoryError::Order { last, next: state });
        }
        let target = &self.plan.target;
        self.events.push(Event {
            transaction_id: self.operation_id.clone().unwrap_or_default(),
            request_id,
            environment_id: target.environment_id.clone(),
            generation: target.generation,
            plan: self.plan.id.clone(),
            ordinal,
            state,
            at,
            authority,
        });
        Ok(())
    }

    /// The request that this operation carries out. `None` in a record from before there was one.
    pub fn request_id(&self) -> Option<&RequestId> {
        self.events.first().map(|event| &event.request_id)
    }

    /// Whether the events are the complete history of exactly this operation, in this generation
    /// of its environment, and lead to what the record says.
    pub fn check_history(&self) -> Result<(), HistoryError> {
        let Some(request_id) = self.request_id() else {
            return Ok(());
        };
        let target = &self.plan.target;
        let mut last = None;
        for (expected, event) in (1..).zip(&self.events) {
            let ordinal = event.ordinal;
            if ordinal != expected {
                let found = ordinal;
                return Err(HistoryError::Ordinal { expected, found });
            }
            let foreign = [
                (
                    "transaction",
                    Some(&event.transaction_id) != self.operation_id.as_ref(),
                ),
                ("request", event.request_id != *request_id),
                ("environment", event.environment_id != target.environment_id),
                (
                    "generation of the environment",
                    event.generation != target.generation,
                ),
                ("plan", event.plan != self.plan.id),
            ];
            if let Some((what, _)) = foreign.into_iter().find(|(_, is_other)| *is_other) {
                return Err(HistoryError::Foreign { ordinal, what });
            }
            let next = event.state;
            if !next.follows(last) {
                return Err(HistoryError::Order { last, next });
            }
            last = Some(next);
        }
        let known = self.outcome.as_ref().map(|outcome| outcome.state);
        let fits = match last {
            Some(TransactionState::RepairRequired) => known == Some(OutcomeState::NeedsRepair),
            Some(TransactionState::Finalized) => {
                known.is_some_and(|state| state != OutcomeState::NeedsRepair)
            }
            _ => known.is_none(),
        };
        fits.then_some(()).ok_or(HistoryError::Outcome)
    }
}
