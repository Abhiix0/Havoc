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
type Data<T> = T extends Check<infer V> ? V : never;
const profile=oneOf("python","javaScript","typeScript");
const entry:Check<[string,Data<typeof profile>]>=(v):v is [string,Data<typeof profile>] =>
  Array.isArray(v)&&v.length===2&&text(v[0])&&v[0].length<=128&&profile(v[1]);
export const runtimeReadiness=record({
  projectId:hash, entries:array(entry,256), state:oneOf("configurationRequired","unsupported","dependenciesRequired","recoveryBlocked","isolationUnavailable","ready"),reason:text
});
export type RuntimeReadiness=Data<typeof runtimeReadiness>;
const configuration=record({
  projectId:hash,entry:text,profile,port:uint,variable:oneOf("DEPENDENCY_URL","PAYMENT_SERVICE_URL","INVENTORY_SERVICE_URL"),
  readinessPath:text,readinessStatus:uint,readinessMs:uint,pollMs:uint,path:text,method:oneOf("GET","POST"),
  expectedStatus:uint,assertion:oneOf("statusOnly","ok","value42"),requestMs:uint,count:uint
});
export type ApplicationConfig=Data<typeof configuration>;
const binding=record({project:hash,manifest:hash,lock:hash,version:text,adapter:oneOf("python-unittest-v1","node-test-v1"),
  identity:record({inputDigest:hash,payloadDigest:hash})});
const application=record({config:configuration,protocol:uint,driverDigest:hash,dependencies:nullable(binding)});
export type Application=Data<typeof application>;
export const target = oneOf(...fixtures,"imported");
export function validApplication<T extends {fixture:string}>(v:T):v is T & {application?:Application}{
  if(v.fixture!=="imported")return !("application" in v);
  if(!("application" in v) || !application(v.application))return false;
  const {config:c,protocol,dependencies:d}=v.application;
  return protocol===1 && c.count>=5 && c.count<=7 && c.port>=1024 && c.port<=65535 &&
    [c.path,c.readinessPath].every(p=>/^\/[\w/-]{0,95}$/.test(p)&&!p.includes("//")) &&
    (!d || (d.project===c.projectId && (d.adapter==="python-unittest-v1")===(c.profile==="python")));
}
const planBase = record({ id, fixture:target, baseline: snapshot, faultSnapshot: snapshot, image: record({ id: text, reference: text }),
  topology: text, network: oneOf("disabled"), schedule, observationRequests: uint, limits, totalMs: uint });
type Plan=Data<typeof planBase>&{application?:Application};
const plan:Check<Plan>=(v):v is Plan=>planBase(v)&&validApplication(v)&&(!v.application || v.application.config.count===v.observationRequests);
const verdict = oneOf("resilient", "degraded", "failed", "inconclusive", "timedOut", "cancelled", "notRun");
const availability = oneOf("available", "degraded", "failed");
const request = record({ index: uint, attempt: uint, status: nullable(uint),
  kind: oneOf("ok", "status", "timeout", "interrupted", "invalid"), durationMs: uint });
const event = record({ request: uint, state: oneOf("scheduled", "activated", "skipped", "failed"),
  lifecycle: nullable(oneOf("stopped", "terminated")) });
const timeline = record({ requests: array(request, 10), faults: array(event, 10), application: array(availability, 5),
  restorations: array(record({ afterRequest: uint, durationMs: uint }), 1) });
const metrics = record({ attempted: uint, successful: uint, failures: uint, retries: uint, totalRequestMs: uint });
const http=record({
  readyMs:nullable(uint),
  reason:oneOf("complete","startupExit","readinessTimeout","isolation","applicationExit","infrastructure","missingDependency","baselineFailure"),
  rows:array(record({index:uint,startedMs:uint,durationMs:uint,kind:oneOf("ok","status","interrupted","invalid","timeout"),
    status:nullable(uint),alive:boolean,dependency:boolean,activationMs:nullable(uint),removedMs:nullable(uint)}),7)
});
const stageBase = record({ verdict, timeline: nullable(timeline), metrics: nullable(metrics), cleanupVerified: nullable(boolean) });
type Stage = Data<typeof stageBase>&{http?:Data<typeof http>};
export const stage:Check<Stage>=(v):v is Stage=>stageBase(v)&&(!("http" in v)||(v.timeline===null&&http(v.http)));
const report = record({ id, fixture:target, schedule, baseline: stage, fault: stage,
  recovery: oneOf("havocRestoration", "observedAfterFault", "noLossObserved", "unverified"), cleanupVerified: boolean });

const options = record({ fixtures: array(fixture, 2), faults: array(fault, 7) });
const runtimeBase = record({ plan: nullable(plan), authorization: oneOf("required", "approved", "expired", "consumed"),
  progress: nullable(oneOf("baseline", "fault", "cleanup","preparingResources","startingDependency","startingApplication","waitingForReadiness","applyingFault","observingRecovery")), result: nullable(report), recoveryPending: boolean });

type Schedule=typeof schedule extends Check<infer T>?T:never;
export type RuntimeOptions=(typeof options extends Check<infer T>?T:never)&{schedules?:Schedule[]};
export const isRuntimeOptions:Check<RuntimeOptions>=(value):value is RuntimeOptions=>options(value)&&
  (!("schedules" in value)||array(schedule,7)(value.schedules));
export type RuntimeView=Data<typeof runtimeBase>&{preparing?:string|null};
export const isRuntimeView:Check<RuntimeView>=(v):v is RuntimeView=>runtimeBase(v)&&(!("preparing" in v)||nullable(id)(v.preparing));
