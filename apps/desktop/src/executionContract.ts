import { array, nullable, oneOf, record, text, boolean, type Check } from "./ipcValidation";

export const isScenario = oneOf("success", "failure", "delayed", "mixed", "highVolume", "descendants", "timeout");
export type Scenario = "success" | "failure" | "delayed" | "mixed" | "highVolume" | "descendants" | "timeout";

export interface FixtureOption {
  id: Scenario;
  label: string;
}

export type Outcome = "passed" | "failed" | "timedOut" | "cancelled" | "executionError";

const isRunId: Check<number> = (value): value is number =>
  typeof value === "number" && Number.isInteger(value) && value > 0 && value <= 0xffffffff;

const elapsed: Check<number> = (value): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

const exitCode: Check<number> = (value): value is number =>
  typeof value === "number" && Number.isInteger(value) && value >= -0x80000000 && value <= 0x7fffffff;

const origins = oneOf("stdout", "stderr");
export interface StreamOutput {
  stream: "stdout" | "stderr";
  text: string;
  truncated: boolean;
}

const boundedText: Check<string> = (value): value is string =>
  text(value) && value.length <= 64 * 1024;

const streams = array(record<StreamOutput>({ stream: origins, text: boundedText, truncated: boolean }), 2);

export interface ExecutionResult {
  reason: "exited" | "timedOut" | "cancelled" | "executionError";
  exitCode: number | null;
  error: string | null;
  cleanup: "notStarted" | "verified" | "unverified";
}

export interface LabSnapshot {
  scenario: Scenario;
  run: {
    id: number;
    state: "running" | "finished";
    elapsedMs: number;
    output: StreamOutput[];
    result: ExecutionResult | null;
  };
  outcome: Outcome | null;
}

const wireSnapshot = record<LabSnapshot>({
  scenario: isScenario,
  run: record<LabSnapshot["run"]>({
    id: isRunId,
    state: oneOf("running", "finished"),
    elapsedMs: elapsed,
    output: streams,
    result: nullable(record<ExecutionResult>({
      reason: oneOf("exited", "timedOut", "cancelled", "executionError"),
      exitCode: nullable(exitCode),
      error: nullable(oneOf(
        "invalidExecutable", "invalidWorkingDirectory", "invalidArguments", "invalidEnvironment",
        "invalidLimits", "runtimeUnavailable", "workspaceUnavailable", "workspaceCleanupFailed",
        "supervisionUnavailable", "spawnFailed", "waitFailed", "outputFailed", "cleanupUnverified",
      )),
      cleanup: oneOf("notStarted", "verified", "unverified"),
    })),
  }),
  outcome: nullable(oneOf("passed", "failed", "timedOut", "cancelled", "executionError")),
});

export function isLabSnapshot(value: unknown): value is LabSnapshot {
  if (!wireSnapshot(value)) return false;
  const { run, outcome } = value;
  if (run.output[0]?.stream !== "stdout" || run.output[1]?.stream !== "stderr") return false;
  return run.state === "running"
    ? run.result === null && outcome === null
    : run.result !== null && outcome !== null;
}

const options = array(record<FixtureOption>({ id: isScenario, label: text }), 7);
export function isFixtureOptions(value: unknown): value is FixtureOption[] {
  return options(value) && value.length > 0 && new Set(value.map((item) => item.id)).size === value.length;
}
