import { array, nullable, oneOf, record, text, type Check } from "./ipcValidation";
import { conclusion, observation, selection, transition } from "./experimentContract";

const uint: Check<number> = (value): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const uuid: Check<string> = (value): value is string => typeof value === "string" && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);
const digest: Check<string> = (value): value is string => typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
const version: Check<1> = (value): value is 1 => value === 1;
const complete = oneOf("complete", "partial", "missing");
const category = oneOf("testDetectionWeakness", "observedApplicationFailure", "resilienceWeakness",
  "observedResilience", "recoveryBehaviour", "testDetectionObservation", "baselineFailure",
  "infrastructureFailure", "safetyAndCleanup", "insufficientEvidence");
const rule = oneOf("survivingBoundary", "survivingEquality", "survivingComparison", "survivingArithmetic",
  "survivingBoolean", "survivingCondition", "survivingReturn", "detectedMutation", "invalidMutation",
  "mutationInconclusive", "mutationNotRun", "testDiscoveryChanged", "missingBaseline", "failedBaseline",
  "faultUnverified", "runtimeResilient", "runtimeDegraded", "runtimeFailed", "runtimeRetry",
  "havocRestoration", "observedRecovery", "timedOut", "cancelled", "interrupted", "rejected",
  "cleanupPending", "evidenceUnavailable", "unittestImportError", "unittestDiscoveryError", "noExecutedTests");
const reference = record({ kind: oneOf("stage", "transition"), index: uint });
export type EvidenceReference = typeof reference extends Check<infer T> ? T : never;
const boundedReference: Check<EvidenceReference> = (value): value is EvidenceReference =>
  reference(value) && value.index <= (value.kind === "stage" ? 6 : 16);

export const isFinding = record({
  id: digest, experimentId: uuid, selection, rule, ruleVersion: version, category,
  severity: oneOf("information", "attention", "blocking"), confidence: oneOf("observed", "limited"),
  completeness: complete, title: text, observed: text, interpretation: text, limitation: text,
  location: nullable(record({ path: text, location: record({ line: uint, column: uint }) })),
  evidence: array(boundedReference, 17),
  guidance: record({ investigate: text, why: text, verify: text, resolved: text }),
});
const percent: Check<number> = (value): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= 100;
const score = record({
  percent: nullable(percent), denominator: uint,
  counts: record({ killed: uint, survived: uint, invalid: uint, timedOut: uint, cancelled: uint, inconclusive: uint, notRun: uint }),
});
const report = record({
  experimentId: uuid, ruleSetVersion: version, selection, recordedConclusion: nullable(conclusion),
  executionOutcome: nullable(oneOf("completed", "failed", "cancelled", "timedOut", "rejected", "interrupted")),
  completeness: complete, cleanup: nullable(oneOf("pending", "verified", "recoveryRequired")), unresolvedResources: uint,
  mutationScore: nullable(score), findings: array(isFinding, 32), omitted: uint, limitations: array(text, 8),
});
export type InvestigationReport = typeof report extends Check<infer T> ? T : never;
export type Finding = typeof isFinding extends Check<infer T> ? T : never;
export const isInvestigationReport: Check<InvestigationReport> = (value): value is InvestigationReport =>
  report(value) && value.findings.every((item) => item.experimentId === value.experimentId
    && item.selection.family === value.selection.family) && (!value.mutationScore ||
      (value.mutationScore.denominator === value.mutationScore.counts.killed + value.mutationScore.counts.survived &&
       (value.mutationScore.denominator === 0) === (value.mutationScore.percent === null)));

export function verifyEvidence(value: unknown, id: string, reference: EvidenceReference): value is import("./experimentContract").ExperimentDetail["observations"][number] | import("./experimentContract").ExperimentDetail["transitions"][number] {
  return reference.kind === "stage"
    ? observation(value) && value.stage === reference.index && value.evidenceId === `${id}:${reference.index}`
    : transition(value) && value.sequence === reference.index;
}
