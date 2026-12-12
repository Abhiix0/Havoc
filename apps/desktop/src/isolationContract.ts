import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";

export type IsolationScenario = "verify" | "wait" | "timeout";

export interface IsolationView {
  engine: { version: string; image: string } | null;
  issue: string | null;
  plan: {
    id: string;
    scope: { id: string; kind: "fixture" };
    snapshot: { id: string; digest: string };
    scenario: IsolationScenario;
    isolation: { mode: "linuxContainer"; network: "disabled" };
    image: { reference: string; id: string };
    executable: string;
    arguments: string[];
    limits: {
      cpuMillis: number; memoryMib: number; pids: number;
      tmpMib: number; timeoutMs: number; outputBytes: number;
    };
  } | null;
  authorization: "required" | "approved" | "expired" | "consumed";
  running: string | null;
  result: {
    outcome: "passed" | "failed" | "timedOut" | "cancelled" | "rejected";
    exitCode: number | null;
    stdout: string;
    stderr: string;
    truncated: boolean;
    cleanupVerified: boolean;
    error: string | null;
  } | null;
  recoveryPending: boolean;
}

const integer: Check<number> = (value): value is number => typeof value === "number" && Number.isSafeInteger(value);
const positive: Check<number> = (value): value is number => integer(value) && value > 0;
const uuid: Check<string> = (value): value is string =>
  text(value) && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);
const hash: Check<string> = (value): value is string => text(value) && /^[a-f0-9]{64}$/.test(value);
const output: Check<string> = (value): value is string => text(value) && value.length <= 3 * 16_384;

export const isIsolationView = record<IsolationView>({
  engine: nullable(record({ version: text, image: text })),
  issue: nullable(text),
  plan: nullable(record({
    id: uuid, scope: record({ id: uuid, kind: oneOf("fixture") }),
    snapshot: record({ id: uuid, digest: hash }), scenario: oneOf("verify", "wait", "timeout"),
    isolation: record({ mode: oneOf("linuxContainer"), network: oneOf("disabled") }),
    image: record({ reference: text, id: text }),
    executable: text, arguments: array(text, 8),
    limits: record({
      cpuMillis: positive, memoryMib: positive, pids: positive, tmpMib: positive,
      timeoutMs: positive, outputBytes: positive,
    }),
  })),
  authorization: oneOf("required", "approved", "expired", "consumed"),
  running: nullable(uuid),
  result: nullable(record({
    outcome: oneOf("passed", "failed", "timedOut", "cancelled", "rejected"),
    exitCode: nullable(integer), stdout: output, stderr: output,
    truncated: boolean, cleanupVerified: boolean, error: nullable(text),
  })),
  recoveryPending: boolean,
});
