use std::time::Instant;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::Cleanup;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Draft,
    Preparing,
    AwaitingAuthorization,
    Authorized,
    RunningBaseline,
    RunningExperiment,
    Cancelling,
    CleaningUp,
    Terminal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Completed,
    Failed,
    Cancelled,
    TimedOut,
    Rejected,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Prepare,
    Prepared,
    Authorize,
    Start,
    BaselinePassed,
    Cancel,
    Stop(Outcome),
    Cleaned(Cleanup),
    Reconciled,
}

#[derive(Debug, PartialEq, Eq, Error)]
pub enum TransitionError {
    #[error("The experiment lifecycle transition is invalid.")]
    Invalid,
    #[error("The experiment execution deadline has expired.")]
    Deadline,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    state: State,
    outcome: Option<Outcome>,
    cleanup: Cleanup,
}

impl Default for Lifecycle {
    fn default() -> Self {
        Self {
            state: State::Draft,
            outcome: None,
            cleanup: Cleanup::Pending,
        }
    }
}

impl Lifecycle {
    pub fn state(&self) -> State {
        self.state
    }

    pub(crate) fn cleanup(&self) -> Cleanup {
        self.cleanup
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome
    }

    pub fn transition(
        &mut self,
        event: Event,
        now: Instant,
        deadline: Instant,
    ) -> Result<(), TransitionError> {
        use Event::*;
        use State::*;
        self.state = match (self.state, event) {
            (Draft, Prepare) => Preparing,
            (Preparing, Prepared) => AwaitingAuthorization,
            (AwaitingAuthorization, Authorize) => Authorized,
            (Authorized, Start) | (RunningBaseline, BaselinePassed) => {
                if now >= deadline {
                    return Err(TransitionError::Deadline);
                }
                if event == Start {
                    RunningBaseline
                } else {
                    RunningExperiment
                }
            }
            (
                Preparing
                | AwaitingAuthorization
                | Authorized
                | RunningBaseline
                | RunningExperiment,
                Cancel,
            ) => Cancelling,
            (RunningExperiment, Stop(outcome @ Outcome::Completed))
            | (
                Preparing
                | AwaitingAuthorization
                | Authorized
                | RunningBaseline
                | RunningExperiment,
                Stop(
                    outcome @ (Outcome::Failed
                    | Outcome::TimedOut
                    | Outcome::Rejected
                    | Outcome::Interrupted),
                ),
            )
            | (Cancelling, Stop(outcome @ (Outcome::Cancelled | Outcome::Interrupted))) => {
                self.outcome = Some(outcome);
                CleaningUp
            }
            (CleaningUp, Cleaned(cleanup @ (Cleanup::Verified | Cleanup::RecoveryRequired))) => {
                self.cleanup = cleanup;
                Terminal
            }
            (Terminal, Reconciled) if self.cleanup == Cleanup::RecoveryRequired => {
                self.cleanup = Cleanup::Verified;
                Terminal
            }
            _ => return Err(TransitionError::Invalid),
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::time::Duration;

    #[test]
    fn gates_execution_and_retains_terminal_outcome_during_reconciliation() {
        use Event::*;
        let mut run = Lifecycle::default();
        let now = Instant::now();
        let deadline = now + Duration::from_secs(1);
        assert_eq!(
            run.transition(Start, now, deadline),
            Err(TransitionError::Invalid)
        );
        for event in [Prepare, Prepared, Authorize, Start] {
            run.transition(event, now, deadline).unwrap();
        }
        assert_eq!(
            run.transition(Start, now, deadline),
            Err(TransitionError::Invalid)
        );
        assert_eq!(
            run.transition(BaselinePassed, deadline, deadline),
            Err(TransitionError::Deadline)
        );
        for event in [
            BaselinePassed,
            Stop(Outcome::Completed),
            Cleaned(Cleanup::RecoveryRequired),
            Reconciled,
        ] {
            run.transition(event, now, deadline).unwrap();
        }
        assert_eq!(run.state(), State::Terminal);
        assert_eq!(run.outcome, Some(Outcome::Completed));
        assert_eq!(run.cleanup, Cleanup::Verified);
    }

    proptest! {
        #[test]
        fn cancellation_never_reenters_execution(events in prop::collection::vec(0..6u8, 0..32)) {
            use Event::*;
            let mut run = Lifecycle::default();
            let now = Instant::now();
            let deadline = now + Duration::from_secs(1);
            for event in [Prepare, Prepared, Authorize, Start, Cancel] {
                run.transition(event, now, deadline).unwrap();
            }
            for event in events {
                let event = [
                    Start, BaselinePassed, Stop(Outcome::Completed), Stop(Outcome::Cancelled),
                    Cleaned(Cleanup::RecoveryRequired), Reconciled,
                ][usize::from(event)];
                let _ = run.transition(event, now, deadline);
                prop_assert!(matches!(run.state(), State::Cancelling | State::CleaningUp | State::Terminal));
            }
        }
    }
}
