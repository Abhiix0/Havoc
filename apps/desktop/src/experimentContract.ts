import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";
import { faults, fixtures } from "./runtimeContract";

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

const selection = either(
  record({ family: oneOf("sourceMutation"), fixture: oneOf("python", "javaScript", "typeScript") }),
  record({ family: oneOf("runtimeFault"), fixture: oneOf(...fixtures), fault: oneOf(...faults) }),
);
const mutationVerdict = oneOf("passed", "testFailed", "killed", "survived", "invalid",
  "timedOut", "cancelled", "inconclusive", "notRun");
const runtimeVerdict = oneOf("resilient", "degraded", "failed", "inconclusive", "timedOut", "cancelled", "notRun");
const metrics = record({ attempted: uint, successful: uint, failures: uint, retries: uint, totalRequestMs: uint });
const conclusion = either(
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

export type ExperimentEntry = typeof entry extends Check<infer T> ? T : never;
export const isExperimentEntry: Check<ExperimentEntry> = (value): value is ExperimentEntry =>
  entry(value) && (value.conclusion === null ||
    (!value.interrupted && value.conclusion.family === value.plan.selection.family));
export const isExperimentHistory = array(isExperimentEntry, 20);

export const isRecoveryView = record({
  blocked: boolean,
  issue: nullable(text),
  blockers: array(record({
    experiment: nullable(id), resource: id, reason: text, action: text, blocksNewExperiments: boolean,
    lastKnownStage: oneOf("intent", "prepared", "creating", "created", "running", "cleaning", "recoveryRequired", "cleaned"),
  }), 64),
});
export type RecoveryView = typeof isRecoveryView extends Check<infer T> ? T : never;
