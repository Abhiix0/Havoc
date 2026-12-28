import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";

const uint: Check<number> = (value): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const int: Check<number> = (value): value is number => typeof value === "number" && Number.isSafeInteger(value);
const percent: Check<number> = (value): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= 100;
const hash: Check<string> = (value): value is string => text(value) && /^[a-f0-9]{64}$/.test(value);
const id: Check<string> = (value): value is string => text(value) && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);
const expression: Check<string> = (value): value is string => text(value) && value.length <= 176;

export const fixtures = ["python", "javaScript", "typeScript"] as const;
export const operators = ["comparison", "arithmetic", "boolean", "negateCondition", "booleanReturn"] as const;
export type Fixture = typeof fixtures[number];
export type Operator = typeof operators[number];
type Language = Fixture | "tsx";

interface Location { line: number; column: number }
export interface Mutation {
  id: string;
  operator: Operator;
  language: Language;
  path: string;
  sourceHash: string;
  range: { start: number; end: number };
  location: Location;
  original: string;
  replacement: string;
}
type FixtureOption = { fixture: Fixture; candidates: Mutation[] };
export type { FixtureOption };
type Snapshot = { id: string; digest: string };
type Diff = { mutation: Mutation; changedHash: string };
type Limits = { cpuMillis: number; memoryMib: number; pids: number; tmpMib: number; timeoutMs: number; outputBytes: number };
interface Plan {
  id: string;
  fixture: Fixture;
  scope: { id: string; kind: "fixture" | "imported" };
  baseline: Snapshot;
  tests: { image: { id: string; reference: string }; executable: string; arguments: string[]; limits: Limits; network: "disabled" };
  mutants: { diff: Diff; snapshot: Snapshot }[];
  maxMutants: number;
  maxTotalMs: number;
}
const verdicts = ["passed", "testFailed", "killed", "survived", "invalid", "timedOut", "cancelled", "inconclusive", "notRun"] as const;
export type Verdict = typeof verdicts[number];
export interface Observation {
  verdict: Verdict;
  reason: string;
  evidence: string | null;
  durationMs: number | null;
  exitCode: number | null;
  cleanupVerified: boolean | null;
}
type Counts = { killed: number; survived: number; invalid: number; timedOut: number; cancelled: number; inconclusive: number; notRun: number };
type Stop = "baselineFailed" | "cancelled" | "deadline" | "authorization" | "preparation" | "cleanup";
interface Report {
  id: string;
  fixture: Fixture;
  baseline: Observation;
  mutants: { diff: Diff; observation: Observation }[];
  score: { percent: number | null; denominator: number; counts: Counts };
  stop: Stop | null;
  cleanupVerified: boolean;
}
export interface MutationView {
  preparing?: string;
  plan: (Plan & {wheels?:WheelBinding;node?:NodeTests}) | null;
  authorization: "required" | "approved" | "expired" | "consumed";
  progress: { baselineFinished: boolean; finished: number; total: number } | null;
  result: Report | null;
  recoveryPending: boolean;
}

type ParseIssue = { kind: "encoding" | "limit" | "grammar" } | { kind: "syntax"; location: Location };
type Issue = { kind: "unreadable" | "unsafeEntry" | "limit" } | { kind: "parse"; detail: ParseIssue };
export type DiscoveryScope = { kind: "project" } | { kind: "directory" | "file"; path: string };
export const discoveryBudget = oneOf("entries", "attempts", "bytes", "acceptedFiles", "depth", "parseWork", "candidateWork");
export const isDiscoveryScope: Check<DiscoveryScope> = (value): value is DiscoveryScope =>
  record({kind: oneOf("project")})(value) ||
  record({kind: oneOf("directory", "file"), path: text})(value);
const importRestriction = oneOf("incompleteInspection", "declaredDependencies", "staleDependencies", "unsupportedRunner", "missingTestDirectory");
export type ImportRestriction = "incompleteInspection" | "declaredDependencies" | "staleDependencies" | "unsupportedRunner" | "missingTestDirectory";

export const importRestrictionText: Record<ImportRestriction, string> = {
  incompleteInspection: "Project inspection is incomplete. Execution prerequisites cannot be verified.",
  declaredDependencies: "Verify the matching wheel or npm tarball folder in Test Candidates and rediscover mutations.",
  staleDependencies: "The manifest, wheel folder or payload changed. Verify dependencies again in Test Candidates.",
  unsupportedRunner: "Use Python unittest or a supported node:test project with root or tests/ .test or .spec files. Pytest, Jest and Vitest remain unavailable.",
  missingTestDirectory: "Choose project-root discovery or provide a tests/ directory.",
};

const bounded: Check<string> = (v): v is string => text(v) && v.length <= 240;
const profile = record({
  runner: oneOf("unittest","node:test","pytest","jest","vitest"),
  state: oneOf("inspectOnly","missingPrerequisite","needsArtifacts","readyToPrepare","unsupported","recoveryBlocked"),
  action: oneOf("dependencies","refresh","recovery","engine","select","inspect"),
  reason: bounded, extensions: bounded, evidence: array(bounded,6),
});
export interface Discovery {
  profiles?: (typeof profile extends Check<infer T> ? T : never)[];
  runner?: "nodeTest";
  scope: DiscoveryScope;
  restriction: ImportRestriction | null;
  selectableIds: string[];
  source: {
    files: { path: string; language: Language; sha256: string; bytes: number }[];
    warnings: { path: string; issue: Issue }[];
    incomplete: boolean;
    rejected: boolean;
    attemptedFiles: number;
    skippedFiles: number;
    bytesInspected: number;
    exhausted: Array<"entries" | "attempts" | "bytes" | "acceptedFiles" | "depth" | "parseWork" | "candidateWork">;
  };
  candidates: Mutation[];
  truncated: boolean;
}

const location = record<Location>({ line: uint, column: uint });
const language = oneOf(...fixtures, "tsx");
const fixture = oneOf(...fixtures);
const baseMutation = record<Mutation>({
  id: hash, operator: oneOf(...operators), language, path: text, sourceHash: hash,
  range: record({ start: uint, end: uint }), location, original: expression, replacement: expression,
});
const mutation: Check<Mutation> = (value): value is Mutation => baseMutation(value)
  && value.range.start < value.range.end && value.location.line > 0 && value.location.column > 0;
const snapshot = record<Snapshot>({ id, digest: hash });
export const diff = record<Diff>({ mutation, changedHash: hash });
const limits = record<Limits>({ cpuMillis: uint, memoryMib: uint, pids: uint, tmpMib: uint, timeoutMs: uint, outputBytes: uint });
const wheelBinding = record({
  project: hash, manifest: hash, lock: hash, version: text, adapter: oneOf("python-unittest-v1","node-test-v1"),
  identity: record({inputDigest: hash, payloadDigest: hash}),
});
export type WheelBinding = typeof wheelBinding extends Check<infer T> ? T : never;
export function hasValidBinding(value: object): value is { wheels?: WheelBinding } {
  return !("wheels" in value) || (wheelBinding(value.wheels) && (value.wheels.adapter === "node-test-v1"
    ? "mapping" in value.wheels && hash(value.wheels.mapping) : !("mapping" in value.wheels)));
}
export interface NodeTests {files: string[]}
export function nodeBinding(value: object): value is {node?: NodeTests} {
  if (!("node" in value)) return true;
  return record({files:array(text,16)})(value.node) && value.node.files.length > 0 &&
    value.node.files.every(file => /^(?:tests\/)?[a-zA-Z0-9._-]+\.(test|spec)\.[cm]?[jt]s$/.test(file));
}
const planBase = record<Plan>({
  id, fixture, scope: record({ id, kind: oneOf("fixture", "imported") }), baseline: snapshot,
  tests: record({ image: record({ id: text, reference: text }), executable: text, arguments: array(text, 8), limits, network: oneOf("disabled") }),
  mutants: array(record({ diff, snapshot }), 6), maxMutants: uint, maxTotalMs: uint,
});
const plan: Check<Plan & {wheels?:WheelBinding;node?:NodeTests}> = (value): value is Plan & {wheels?:WheelBinding;node?:NodeTests} =>
  planBase(value) && hasValidBinding(value) && nodeBinding(value) && (!value.node || (value.scope.kind==="imported" && value.fixture==="javaScript")) && (!value.wheels || (value.scope.kind === "imported" && (value.wheels.adapter==="node-test-v1" ? !!value.node : value.fixture==="python")));
const observation = record<Observation>({
  verdict: oneOf(...verdicts), reason: text, evidence: nullable(oneOf("HAVOC:passed", "HAVOC:assertion", "HAVOC:invalid")),
  durationMs: nullable(uint), exitCode: nullable(int), cleanupVerified: nullable(boolean),
});
const report = record<Report>({
  id, fixture, baseline: observation, mutants: array(record({ diff, observation }), 6),
  score: record({ percent: nullable(percent), denominator: uint,
    counts: record({ killed: uint, survived: uint, invalid: uint, timedOut: uint, cancelled: uint, inconclusive: uint, notRun: uint }) }),
  stop: nullable(oneOf("baselineFailed", "cancelled", "deadline", "authorization", "preparation", "cleanup")), cleanupVerified: boolean,
});
const progress = record<NonNullable<MutationView["progress"]>>({ baselineFinished: boolean, finished: uint, total: uint });
const view = record<Omit<MutationView, "preparing">>({
  plan: nullable(plan), authorization: oneOf("required", "approved", "expired", "consumed"),
  progress: nullable(progress), result: nullable(report), recoveryPending: boolean,
});
export const isMutationView: Check<MutationView> = (value): value is MutationView => view(value)
  && (!("preparing" in value) || id(value.preparing))
  && (!value.progress || Boolean(value.plan && value.progress.total === value.plan.mutants.length
    && value.progress.finished <= value.progress.total))
  && (!value.result || value.result.score.denominator === value.result.score.counts.killed + value.result.score.counts.survived);

const simpleParse = record<{ kind: "encoding" | "limit" | "grammar" }>({ kind: oneOf("encoding", "limit", "grammar") });
const syntax = record<{ kind: "syntax"; location: Location }>({ kind: oneOf("syntax"), location });
const parseIssue: Check<ParseIssue> = (value): value is ParseIssue => simpleParse(value) || syntax(value);
const parse = record<{ kind: "parse"; detail: ParseIssue }>({ kind: oneOf("parse"), detail: parseIssue });
const simpleIssue = record<{ kind: "unreadable" | "unsafeEntry" | "limit" }>({ kind: oneOf("unreadable", "unsafeEntry", "limit") });
const issue: Check<Issue> = (value): value is Issue => simpleIssue(value) || parse(value);
const discovery = record<Omit<Discovery,"runner"|"profiles">>({
  scope: isDiscoveryScope,
  restriction: nullable(importRestriction),
  selectableIds: array(hash, 64),
  source: record({
    files: array(record({ path: text, language, sha256: hash, bytes: uint }), 64),
    warnings: array(record({ path: text, issue }), 64), incomplete: boolean,
    rejected: boolean, attemptedFiles: uint, skippedFiles: uint, bytesInspected: uint,
    exhausted: array(discoveryBudget, 7),
  }),
  candidates: array(mutation, 64), truncated: boolean,
});
export const isMutationDiscovery: Check<Discovery> = (value): value is Discovery =>
  discovery(value) && (!("profiles" in value) || array(profile,5)(value.profiles)) && (!("runner" in value) || value.runner === "nodeTest");
export const isFixtureOptions = array(record<FixtureOption>({ fixture, candidates: array(mutation, 12) }), 3);
