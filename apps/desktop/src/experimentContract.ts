import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";
import { faults, target, validApplication, type Application, schedule, stage } from "./runtimeContract";
import { diff, hasValidBinding, nodeBinding, type NodeTests, type WheelBinding } from "./mutationContract";

const uint: Check<number> = (value): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const id: Check<string> = (value): value is string =>
  typeof value === "string" && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);
const fingerprint: Check<string> = (value): value is string =>
  typeof value === "string" && /^sha256:[a-f0-9]{64}$/.test(value);
const version: Check<1> = (value): value is 1 => value === 1;

function either<A, B>(first: Check<A>, second: Check<B>): Check<A | B> {
  return (value): value is A | B => first(value) || second(value);
}

const sourceBase = record({ family: oneOf("sourceMutation"), fixture: oneOf("python", "javaScript", "typeScript") });
type SourceSelection = (typeof sourceBase extends Check<infer T> ? T : never) & { wheels?:WheelBinding;node?:NodeTests };
const sourceSelection: Check<SourceSelection> = (value): value is SourceSelection =>
  sourceBase(value) && hasValidBinding(value) && nodeBinding(value) && (!value.node || value.fixture==="javaScript") && (!value.wheels || (value.wheels.adapter==="node-test-v1" ? !!value.node : value.fixture==="python"));
const runtimeBase=record({family:oneOf("runtimeFault"),fixture:target,fault:oneOf(...faults)});
type RuntimeSelection=(typeof runtimeBase extends Check<infer V>?V:never)&{application?:Application};
const runtimeSelection:Check<RuntimeSelection>=(v):v is RuntimeSelection=>runtimeBase(v)&&validApplication(v);
export const selection = either(
  sourceSelection,
  runtimeSelection,
);
const mutationVerdict = oneOf("passed", "testFailed", "killed", "survived", "invalid",
  "timedOut", "cancelled", "inconclusive", "notRun");
const runtimeVerdict = oneOf("resilient", "degraded", "failed", "inconclusive", "timedOut", "cancelled", "notRun");
const metrics = record({ attempted: uint, successful: uint, failures: uint, retries: uint, totalRequestMs: uint });
export const conclusion = either(
  record({ family: oneOf("sourceMutation"), baseline: mutationVerdict, mutants: array(mutationVerdict, 6) }),
  record({ family: oneOf("runtimeFault"), baseline: runtimeVerdict, fault: runtimeVerdict,
    recovery: oneOf("havocRestoration", "observedAfterFault", "noLossObserved", "unverified"),
    baselineMetrics: nullable(metrics), faultMetrics: nullable(metrics) }),
);
const entry = record({
  plan: record({ id, selection, fingerprint, schemaVersion: version }),
  createdAt: uint,
  completedAt: nullable(uint),
  conclusion: nullable(conclusion),
  interrupted: boolean,
  unresolvedResources: uint,
});

export type ExperimentEntry = (typeof entry extends Check<infer T> ? T : never) & { projectId?: string | null; lifecycle?:Lifecycle|null };
export const isExperimentEntry: Check<ExperimentEntry> = (value): value is ExperimentEntry =>
  entry(value) && (!("lifecycle" in value)||nullable(lifecycle)(value.lifecycle)) && (!("projectId" in value) || value.projectId === null || typeof value.projectId === "string" && /^[a-f0-9]{64}$/.test(value.projectId)) && (value.conclusion === null ||
    (!value.interrupted && value.conclusion.family === value.plan.selection.family));
export const isExperimentHistory = array(isExperimentEntry, 21);

const completeness = oneOf("complete", "partial", "missing");
const integer: Check<number> = (value): value is number =>
  typeof value === "number" && Number.isSafeInteger(value);
const nodeId: Check<string> = (value): value is string => typeof value==="string" && value.length<=160 &&
  /^(?:tests\/)?[a-zA-Z0-9._-]+\.(test|spec)\.[cm]?[jt]s::[a-zA-Z0-9_. ()-]{1,90}$/.test(value);
const testOutcome = oneOf("passed", "assertionFailure", "error", "importError", "skipped", "expectedFailure", "unexpectedSuccess");
const testIdentity: Check<string> = (value): value is string => typeof value === "string"
  && value.length <= 160 && /^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)+$/.test(value);
type TestOutcome = typeof testOutcome extends Check<infer T> ? T : never;
const testExecution: Check<[string, TestOutcome | null]> = (value): value is [string, TestOutcome | null] =>
    Array.isArray(value) && value.length === 2 && testIdentity(value[0]) && (value[1] === null || testOutcome(value[1]));
const unittestEvidence = record({
  status: oneOf("complete", "incomplete", "discoveryError"),
  discovered: array(testIdentity, 64),
  executed: array(testExecution, 64),
});
const nodeExecution: Check<[string,TestOutcome|null]> = (value): value is [string,TestOutcome|null] =>
  Array.isArray(value) && value.length===2 && nodeId(value[0]) && (value[1]===null || testOutcome(value[1]));
const nodeEvidence = record({adapter:oneOf("nodeTestV1"),status:oneOf("complete","incomplete","discoveryError"),discovered:array(nodeId,64),executed:array(nodeExecution,64)});
const mutationStageBase = record({ family: oneOf("sourceMutation"), diff: nullable(diff), verdict: mutationVerdict,
  assertion: nullable(text), durationMs: nullable(uint), exitCode: nullable(integer),
  cleanupVerified: nullable(boolean), completeness });
type MutationStage = (typeof mutationStageBase extends Check<infer T> ? T : never) &
  { unittest?: (typeof unittestEvidence extends Check<infer T> ? T : never) & {adapter?:"nodeTestV1"; wheels?:WheelBinding} };
const mutationStage: Check<MutationStage> = (value): value is MutationStage =>
  mutationStageBase(value) && (!("unittest" in value) || ((nodeEvidence(value.unittest) && hasValidBinding(value.unittest) && (!value.unittest.wheels || value.unittest.wheels.adapter==="node-test-v1")) || (unittestEvidence(value.unittest) && !("adapter" in value.unittest) && hasValidBinding(value.unittest) && value.unittest.wheels?.adapter!=="node-test-v1")));
const stageEvidence = either(
  mutationStage,
  record({ family: oneOf("runtimeFault"), approvedFault: nullable(schedule),
    observation: stage, restoration: oneOf("havocRestoration", "observedAfterFault", "noLossObserved", "unverified"),
    completeness }),
);
export const observation = record({ evidenceId: text, stage: uint, recordedAt: uint, evidence: stageEvidence });
const lifecycle = record({
    state: oneOf("draft", "preparing", "awaitingAuthorization", "authorized", "runningBaseline",
      "runningExperiment", "cancelling", "cleaningUp", "terminal"),
    outcome: nullable(oneOf("completed", "failed", "cancelled", "timedOut", "rejected", "interrupted")),
    cleanup: oneOf("pending", "verified", "recoveryRequired"),
});
type Lifecycle=typeof lifecycle extends Check<infer T>?T:never;
export const transition = record({sequence:uint,observedAt:uint,lifecycle});
const details = record({ observations: array(observation, 7), transitions: array(transition, 17) });
export type ExperimentDetail = ExperimentEntry & (typeof details extends Check<infer T> ? T : never);
export const isExperimentDetail: Check<ExperimentDetail> = (value): value is ExperimentDetail =>
  isExperimentEntry(value) && details(value) && value.observations.every(({ evidenceId, stage, evidence }) =>
    stage <= 6 && evidenceId === `${value.plan.id}:${stage}` && evidence.family === value.plan.selection.family);

export const isRecoveryView = record({
  blocked: boolean,
  issue: nullable(text),
  blockers: array(record({
    experiment: nullable(id), resource: id, reason: text, action: text, blocksNewExperiments: boolean,
    lastKnownStage: oneOf("intent", "prepared", "creating", "created", "running", "cleaning", "recoveryRequired", "cleaned"),
  }), 64),
});
export type RecoveryView = typeof isRecoveryView extends Check<infer T> ? T : never;
