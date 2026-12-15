import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";

export const fixtures = ["defensive", "fragile"] as const;
export const faults = ["latency", "unavailableResponse", "interruptedConnection", "malformedBody",
  "dependencyUnavailable", "terminateService", "intermittent"] as const;
export type Fixture = typeof fixtures[number];
export type Fault = typeof faults[number];

const uint: Check<number> = (value): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const id: Check<string> = (value): value is string => typeof value === "string" && /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(value);
const hash: Check<string> = (value): value is string => typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
const fixture = oneOf(...fixtures);
const fault = oneOf(...faults);
const snapshot = record({ id, digest: hash });
export const schedule = record({ fault, requests: array(uint, 2), delayMs: uint, restoreService: boolean });
const limits = record({ cpuMillis: uint, memoryMib: uint, pids: uint, tmpMib: uint, timeoutMs: uint, outputBytes: uint });
const plan = record({ id, fixture, baseline: snapshot, faultSnapshot: snapshot, image: record({ id: text, reference: text }),
  topology: text, network: oneOf("disabled"), schedule, observationRequests: uint, limits, totalMs: uint });
const verdict = oneOf("resilient", "degraded", "failed", "inconclusive", "timedOut", "cancelled", "notRun");
const availability = oneOf("available", "degraded", "failed");
const request = record({ index: uint, attempt: uint, status: nullable(uint),
  kind: oneOf("ok", "status", "timeout", "interrupted", "invalid"), durationMs: uint });
const event = record({ request: uint, state: oneOf("scheduled", "activated", "skipped", "failed"),
  lifecycle: nullable(oneOf("stopped", "terminated")) });
const timeline = record({ requests: array(request, 10), faults: array(event, 10), application: array(availability, 5),
  restorations: array(record({ afterRequest: uint, durationMs: uint }), 1) });
const metrics = record({ attempted: uint, successful: uint, failures: uint, retries: uint, totalRequestMs: uint });
export const stage = record({ verdict, timeline: nullable(timeline), metrics: nullable(metrics), cleanupVerified: nullable(boolean) });
const report = record({ id, fixture, schedule, baseline: stage, fault: stage,
  recovery: oneOf("havocRestoration", "observedAfterFault", "noLossObserved", "unverified"), cleanupVerified: boolean });

const options = record({ fixtures: array(fixture, 2), faults: array(fault, 7) });
export const isRuntimeView = record({ plan: nullable(plan), authorization: oneOf("required", "approved", "expired", "consumed"),
  progress: nullable(oneOf("baseline", "fault", "cleanup")), result: nullable(report), recoveryPending: boolean });

type Schedule=typeof schedule extends Check<infer T>?T:never;
export type RuntimeOptions=(typeof options extends Check<infer T>?T:never)&{schedules?:Schedule[]};
export const isRuntimeOptions:Check<RuntimeOptions>=(value):value is RuntimeOptions=>options(value)&&
  (!("schedules" in value)||array(schedule,7)(value.schedules));
export type RuntimeView = typeof isRuntimeView extends Check<infer T> ? T : never;
