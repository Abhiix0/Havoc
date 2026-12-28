import { useEffect, useState } from "react";
import { runtimeCompatibility } from "./ipc";
import type { Application, ApplicationConfig, RuntimeReadiness } from "./runtimeContract";
import { Facts, words } from "./Ghost";

export function useCompatibility(projectId?:string, config?:ApplicationConfig) {
  const [response, set] = useState<{input?:ApplicationConfig; value:RuntimeReadiness}>();
  const [revision, refresh] = useState(0);
  const [error, fail] = useState("");
  useEffect(()=>{
    if (!projectId) return;
    let live=true;
    fail("");
    const timer=setTimeout(()=>{
      void runtimeCompatibility(projectId,config).then(value=>{
        if(live)set({input:config,value});
      },()=>{if(live)fail("Runtime prerequisites could not be verified.");});
    },200);
    return ()=>{live=false;clearTimeout(timer);};
  },[projectId,config,revision]);
  const current=response?.value.projectId===projectId?response:undefined;
  return {entries:current?.value.entries??[],status:current?.input===config?current?.value:undefined,
    error, retry:()=>{set(undefined);refresh(n=>n+1);}};
}

export function RuntimeSummary({projectId}:{projectId:string}) {
  const {status,error}=useCompatibility(projectId);
  return <span>{error || status?.reason || "Checking application files..."}</span>;
}

export function ApplicationReview({app,name}:{app:Application;name?:string}) {
  const c=app.config;
  return <Facts values={{
    Project:<code>{name} {c.projectId}</code>,
    Application:c.profile+" / "+c.entry+" on 127.0.0.1:"+c.port,
    Readiness:"GET "+c.readinessPath+" expects "+c.readinessStatus+" within "+c.readinessMs+" ms, poll "+c.pollMs+" ms",
    Dependency:c.variable+" = http://127.0.0.1:18081/value (synthetic JSON value 42)",
    Workload:c.method+" "+c.path+" expects "+c.expectedStatus+" / "+words(c.assertion)+" within "+c.requestMs+" ms",
    Phases:"Readiness, healthy baseline, scheduled fault and recovery requests. Remove owned containers and snapshots.",
    Payload:app.dependencies?<code>{app.dependencies.identity.inputDigest} / {app.dependencies.identity.payloadDigest}</code>:"No installed dependencies",
    Supervisor:<code>{app.driverDigest}</code>,
  }}/>;
}

type Props={
 projectId:string;
 config?:ApplicationConfig;
 set:(c:ApplicationConfig|undefined)=>void;
 check:ReturnType<typeof useCompatibility>;
 dependencies?:()=>void;
};
export function ApplicationFields({projectId,config:c,set,check,dependencies}:Props){
  const select=(path:string)=>{
    const found=check.entries.find(([name])=>name===path);
    set(found?{entry:found[0],profile:found[1],projectId,port:8080,variable:"DEPENDENCY_URL",
      readinessPath:"/ready",readinessStatus:200,readinessMs:3000,pollMs:50,
      method:"GET",path:"/fragile",expectedStatus:200,assertion:"value42",requestMs:600,count:5}:undefined);
  };
  const field=(label:string,key:"port"|"readinessStatus"|"readinessMs"|"pollMs"|"expectedStatus"|"requestMs"|"count",min:number,max:number)=>
    c&&<label>{label} ({min}-{max}) <input type="number" min={min} max={max} value={c[key]} onChange={e=>set({...c,[key]:Number(e.target.value)})}/></label>;
  return <div className="stack">
    <p>Trusted HTTP applications only. Listen on HOST and PORT. Use exactly one GET to the synthetic dependency URL per workload request. No third-party endpoints.</p>
    <label>Entry point and runtime <select value={c?.entry??""} onChange={e=>select(e.target.value)}>
      <option value="">Select an application file</option>
      {check.entries.map(([file,p])=><option key={file} value={file}>{file} / {p}</option>)}
    </select></label>
    {c&&<>
      {field("Port","port",1024,65535)}
      <label>Dependency variable <select value={c.variable} onChange={e=>set({...c,variable:e.target.value as ApplicationConfig["variable"]})}>
        {["DEPENDENCY_URL","PAYMENT_SERVICE_URL","INVENTORY_SERVICE_URL"].map(v=><option key={v}>{v}</option>)}
      </select></label>
      <p>Proxy GET /value returns synthetic JSON {"{\"value\":42}"}. POST workloads send the same fixed JSON.</p>
      <label>Readiness path <input maxLength={96} value={c.readinessPath} onChange={e=>set({...c,readinessPath:e.target.value})}/></label>
      <div className="row">{field("Readiness status","readinessStatus",200,299)}{field("Deadline ms","readinessMs",300,3000)}{field("Poll ms","pollMs",25,200)}</div>
      <div className="row">
        <label>Method <select value={c.method} onChange={e=>set({...c,method:e.target.value==="POST"?"POST":"GET"})}><option>GET</option><option>POST</option></select></label>
        <label>Request path <input maxLength={96} value={c.path} onChange={e=>set({...c,path:e.target.value})}/></label>
        <label>Response assertion <select value={c.assertion} onChange={e=>set({...c,assertion:e.target.value as ApplicationConfig["assertion"]})}>
          <option value="value42">Exact synthetic JSON</option><option value="ok">Exact text ok</option><option value="statusOnly">Status only</option>
        </select></label>
      </div>
      <div className="row">{field("Expected status","expectedStatus",200,299)}{field("Request ms","requestMs",100,800)}{field("Requests per stage","count",5,7)}</div>
    </>}
    <p role="status">{check.error || check.status?.reason || "Checking configuration..."}</p>
    <div className="row"><button onClick={check.retry}>Recheck prerequisites</button>
      {check.status?.state==="dependenciesRequired" && <button onClick={dependencies}>Set up dependencies</button>}</div>
  </div>;
}
