//! Single-use authorization and sequential execution of owned mutation fixtures.

use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use crate::{
    experiment::{
        coordinator::ExecutionLifecycle,
        lifecycle::{Event, Outcome as RunOutcome},
    },
    isolation::{Docker, FixtureResult, Outcome},
    mutation_plan::{MAX_EXPERIMENT_MS, MAX_MUTANTS, Plan},
    registry::Registry,
    safety::{
        ApprovalStore, AuthorizationState, MAX_PLAN_AGE, Rejection, ResourceId, ScopeKind,
        valid_digest,
    },
};

#[derive(Default)]
pub struct MutationAuthorizations(ApprovalStore<Plan>);

impl MutationAuthorizations {
    /// Only record this after the owner accepts the exact plan in a native dialog.
    pub fn record_native_approval(&self, plan: &Plan) -> Result<(), Rejection> {
        let now = Instant::now();
        validate(plan, now)?;
        self.0.approve(plan.id, plan, now)
    }

    pub fn state(&self, id: ResourceId) -> Result<AuthorizationState, Rejection> {
        self.0.state(id)
    }

    pub fn consume(&self, plan: &Plan) -> Result<AuthorizedMutation, Rejection> {
        let now = Instant::now();
        validate(plan, now)?;
        let until = self.0.consume(plan.id, plan, now)?;
        let deadline = (now + Duration::from_millis(plan.max_total_ms.into()))
            .min(until)
            .min(plan.prepared + MAX_PLAN_AGE);
        Ok(AuthorizedMutation {
            plan: plan.clone(),
            until,
            deadline,
        })
    }
}

pub struct AuthorizedMutation {
    plan: Plan,
    until: Instant,
    deadline: Instant,
}

impl AuthorizedMutation {
    pub(crate) fn plan(&self) -> &Plan {
        &self.plan
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(crate) fn revalidate(&self) -> Result<(), Rejection> {
        let now = Instant::now();
        validate(&self.plan, now)?;
        if now >= self.until {
            return Err(Rejection::ApprovalExpired);
        }
        Ok(())
    }
}

fn validate(plan: &Plan, now: Instant) -> Result<(), Rejection> {
    if now.saturating_duration_since(plan.prepared) >= MAX_PLAN_AGE {
        return Err(Rejection::StalePlan);
    }
    if plan.wheels.as_ref().is_some_and(|w| {
        !w.valid()
            || w.mapping.is_some() != plan.node.is_some()
            || plan.project_id.as_ref() != Some(&w.project)
            || plan.scope.kind != ScopeKind::Imported
    }) {
        return Err(Rejection::ImportedExecution);
    }
    let expected = match (plan.scope.kind, plan.unittest, &plan.node) {
        (ScopeKind::Imported, None, Some(node))
            if plan.fixture == crate::mutation_plan::Fixture::JavaScript
                && plan.mutants.iter().all(|m| {
                    crate::node_test::NodeTests::supports(
                        &m.diff.mutation.path,
                        m.diff.mutation.language,
                    )
                }) =>
        {
            node.specification()
                .map_err(|_| Rejection::ImportedExecution)?
        }

        (ScopeKind::Fixture, None, None) => plan.fixture.tests(),
        (ScopeKind::Imported, Some(discovery), None)
            if plan.fixture == crate::mutation_plan::Fixture::Python
                && plan.mutants.iter().all(|mutant| {
                    mutant.diff.mutation.language == crate::source::Language::Python
                        && !crate::mutation::test_or_declaration(&mutant.diff.mutation.path)
                }) =>
        {
            if plan.wheels.is_some() {
                discovery.with_wheels()
            } else {
                discovery.specification()
            }
        }
        _ => return Err(Rejection::ImportedExecution),
    };
    if plan.tests != expected
        || plan.max_mutants != MAX_MUTANTS
        || plan.max_total_ms != MAX_EXPERIMENT_MS
        || !(1..=MAX_MUTANTS).contains(&plan.mutants.len())
    {
        return Err(Rejection::PlanChanged);
    }
    if !valid_digest(&plan.baseline.digest)
        || plan.mutants.iter().any(|mutant| {
            !valid_digest(&mutant.snapshot.digest)
                || !crate::mutation_plan::mutation_binding(&plan.baseline, &mutant.diff.mutation)
                    .is_ok_and(|expected| expected == mutant.binding)
        })
    {
        return Err(Rejection::InvalidSnapshot);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BatchStop {
    BaselineFailed,
    Cancelled,
    Deadline,
    Authorization,
    Preparation,
    Cleanup,
}

#[derive(Clone, Debug)]
pub enum Step {
    NotRun,
    Invalid,
    Rejected,
    Executed {
        result: FixtureResult,
        duration_ms: u64,
    },
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub baseline_finished: bool,
    pub finished: usize,
    pub total: usize,
}

pub struct BatchEvidence {
    pub plan: Plan,
    pub baseline: Step,
    pub mutants: Vec<Step>,
    pub stop: Option<BatchStop>,
    pub cleanup_verified: bool,
}

pub async fn execute(
    docker: &Docker,
    registry: &Registry,
    approval: AuthorizedMutation,
    cancel: watch::Receiver<bool>,
    progress: watch::Sender<Progress>,
) -> BatchEvidence {
    execute_tracked(docker, registry, approval, cancel, progress, None).await
}

pub(crate) async fn execute_tracked(
    docker: &Docker,
    registry: &Registry,
    approval: AuthorizedMutation,
    mut cancel: watch::Receiver<bool>,
    progress: watch::Sender<Progress>,
    lifecycle: Option<ExecutionLifecycle<'_>>,
) -> BatchEvidence {
    let mut evidence = BatchEvidence {
        plan: approval.plan.clone(),
        baseline: Step::NotRun,
        mutants: vec![Step::NotRun; approval.plan.mutants.len()],
        stop: None,
        cleanup_verified: false,
    };
    progress.send_replace(Progress {
        total: evidence.mutants.len(),
        ..Progress::default()
    });
    evidence.stop = run_batch(
        docker,
        registry,
        &approval,
        &mut cancel,
        &progress,
        &mut evidence,
        lifecycle.as_ref(),
    )
    .await;
    if let Some(lifecycle) = &lifecycle {
        let outcome = match evidence.stop {
            None => RunOutcome::Completed,
            Some(BatchStop::Cancelled) => RunOutcome::Cancelled,
            Some(BatchStop::Deadline) => RunOutcome::TimedOut,
            Some(BatchStop::Authorization) => RunOutcome::Rejected,
            Some(BatchStop::BaselineFailed)
                if matches!(&evidence.baseline,
                Step::Executed { result, .. } if result.outcome == Outcome::TimedOut) =>
            {
                RunOutcome::TimedOut
            }
            Some(_) => RunOutcome::Failed,
        };
        if registry.stop_experiment(lifecycle.id, outcome).is_err() {
            evidence.stop = Some(BatchStop::Preparation);
        }
    }
    evidence.cleanup_verified = approval.plan.discard(registry).is_ok();
    if let Some(lifecycle) = lifecycle {
        evidence.cleanup_verified &= registry
            .record_experiment_cleanup(lifecycle.id, evidence.cleanup_verified)
            .is_ok();
    }
    if !evidence.cleanup_verified {
        evidence.stop = Some(BatchStop::Cleanup);
    }
    evidence
}

async fn run_batch(
    docker: &Docker,
    registry: &Registry,
    approval: &AuthorizedMutation,
    cancel: &mut watch::Receiver<bool>,
    progress: &watch::Sender<Progress>,
    evidence: &mut BatchEvidence,
    lifecycle: Option<&ExecutionLifecycle<'_>>,
) -> Option<BatchStop> {
    let plan = approval.plan();
    if let Some(reason) = blocked(approval, cancel) {
        return Some(reason);
    }
    if plan.verify_baseline(registry).is_err() {
        evidence.baseline = Step::Rejected;
        return Some(BatchStop::Preparation);
    }
    if lifecycle.is_some_and(|run| run.transition(Event::Start, approval.deadline()).is_err()) {
        return Some(BatchStop::Preparation);
    }
    let baseline_start = Instant::now();
    let baseline = docker
        .execute_mutation_step(registry, approval, None, cancel)
        .await;
    let advance = step_stop(approval, cancel, &baseline, true, true);
    evidence.baseline = Step::Executed {
        result: baseline,
        duration_ms: elapsed(baseline_start),
    };
    if lifecycle.is_some_and(|run| {
        run.registry
            .record_stage(
                run.id,
                0,
                &crate::experiment::observations::StageEvidence::mutation_stage(
                    None,
                    plan.adapter(),
                    plan.wheels.as_ref(),
                    &evidence.baseline,
                    None,
                ),
            )
            .is_err()
    }) {
        return Some(BatchStop::Preparation);
    }
    progress.send_modify(|state| state.baseline_finished = true);
    if advance.is_some() {
        return advance;
    }
    if lifecycle.is_some_and(|run| {
        run.transition(Event::BaselinePassed, approval.deadline())
            .is_err()
    }) {
        return Some(BatchStop::Preparation);
    }

    let mutant_count = evidence.mutants.len();
    for (index, result) in evidence.mutants.iter_mut().enumerate() {
        if let Some(reason) = blocked(approval, cancel) {
            return Some(reason);
        }
        let started = Instant::now();
        let run = docker
            .execute_mutation_step(registry, approval, Some(index), cancel)
            .await;
        let stop = step_stop(approval, cancel, &run, false, index + 1 < mutant_count);
        *result = Step::Executed {
            result: run,
            duration_ms: elapsed(started),
        };
        if store_mutant(lifecycle, plan, index, result, &evidence.baseline).is_err() {
            return Some(BatchStop::Preparation);
        }
        progress.send_modify(|state| state.finished += 1);
        if stop.is_some() {
            return stop;
        }
    }
    None
}

fn store_mutant(
    lifecycle: Option<&ExecutionLifecycle<'_>>,
    plan: &Plan,
    index: usize,
    step: &Step,
    baseline: &Step,
) -> Result<(), crate::registry::RegistryError> {
    if let Some(run) = lifecycle {
        run.registry.record_stage(
            run.id,
            index + 1,
            &crate::experiment::observations::StageEvidence::mutation_stage(
                Some(plan.mutants[index].diff.clone()),
                plan.adapter(),
                plan.wheels.as_ref(),
                step,
                Some(baseline),
            ),
        )?;
    }
    Ok(())
}

fn step_stop(
    approval: &AuthorizedMutation,
    cancel: &watch::Receiver<bool>,
    result: &FixtureResult,
    baseline: bool,
    more_work: bool,
) -> Option<BatchStop> {
    if !result.cleanup_verified {
        return Some(BatchStop::Cleanup);
    }
    if result.outcome == Outcome::Cancelled {
        return Some(BatchStop::Cancelled);
    }
    // An exited workload already has an authoritative result. Once the last
    // workload exits, time spent verifying and cleaning up cannot undo that result.
    if (more_work || !matches!(result.outcome, Outcome::Passed | Outcome::Failed))
        && let Some(reason) = blocked(approval, cancel)
    {
        return Some(reason);
    }
    if baseline
        && !(if let Some(adapter) = approval.plan().adapter() {
            crate::unittest::bound(adapter, result, approval.plan().wheels.as_ref())
                .is_some_and(|evidence| evidence.baseline_passed())
        } else {
            crate::mutation_results::tests_passed(result)
        })
    {
        return Some(BatchStop::BaselineFailed);
    }
    if result.outcome == Outcome::Rejected {
        return Some(BatchStop::Preparation);
    }
    None
}

fn blocked(approval: &AuthorizedMutation, cancel: &watch::Receiver<bool>) -> Option<BatchStop> {
    if *cancel.borrow() || cancel.has_changed().is_err() {
        Some(BatchStop::Cancelled)
    } else if Instant::now() >= approval.deadline() {
        Some(BatchStop::Deadline)
    } else if approval.revalidate().is_err() {
        Some(BatchStop::Authorization)
    } else {
        None
    }
}

fn elapsed(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::mutation_plan::Fixture;

    #[test]
    fn modified_and_replayed_batches_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::open(temp.path()).unwrap();
        let plan = Plan::prepare(&registry, Fixture::JavaScript, &[]).unwrap();
        let approvals = MutationAuthorizations::default();
        assert_eq!(
            approvals.consume(&plan).err(),
            Some(Rejection::ApprovalRequired)
        );
        approvals.record_native_approval(&plan).unwrap();
        let mut changed = plan.clone();
        assert!(changed.mutants.pop().is_some());
        assert_eq!(
            approvals.consume(&changed).err(),
            Some(Rejection::PlanChanged)
        );
        let mut permit = approvals.consume(&plan).unwrap();
        let (send, requests) = watch::channel(false);
        let baseline = FixtureResult {
            outcome: Outcome::Failed,
            exit_code: Some(11),
            stdout: "HAVOC:assertion\n".into(),
            stderr: String::new(),
            truncated: false,
            cleanup_verified: true,
            error: None,
        };
        assert_eq!(
            step_stop(&permit, &requests, &baseline, true, true),
            Some(BatchStop::BaselineFailed)
        );
        permit.deadline = Instant::now();
        assert_eq!(blocked(&permit, &requests), Some(BatchStop::Deadline));
        assert_eq!(
            step_stop(&permit, &requests, &baseline, false, true),
            Some(BatchStop::Deadline)
        );
        assert_eq!(step_stop(&permit, &requests, &baseline, false, false), None);
        let mut timed_out = baseline;
        timed_out.outcome = Outcome::TimedOut;
        assert_eq!(
            step_stop(&permit, &requests, &timed_out, false, false),
            Some(BatchStop::Deadline)
        );
        send.send_replace(true);
        assert_eq!(blocked(&permit, &requests), Some(BatchStop::Cancelled));
        assert_eq!(approvals.consume(&plan).err(), Some(Rejection::Replayed));
    }
}
