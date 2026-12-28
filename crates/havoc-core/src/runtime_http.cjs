// Fixed Node transport for the loopback proxy. No public dependency or control listener.
const http = require('node:http');
const fs = require('node:fs');
const {Worker} = require('node:worker_threads');
const {spawn} = require('node:child_process');
const {setTimeout: pause} = require('node:timers/promises');
const [config, schedule] = JSON.parse(process.argv[1]);
const host = '127.0.0.1';
const origin = performance.now();
const elapsed = () => Math.floor(performance.now() - origin);
const result = {rows: [], readyMs:null};
let service, current, broken=false;
const body = '{"value":42}';

function start() {
  service = new Worker(
    "const {parentPort:p}=require('node:worker_threads');p.on('message',m=>m===0?p.close():p.postMessage('{\"value\":42}'))",
    {eval:true, env:{}, resourceLimits:{maxOldGenerationSizeMb:8}});
  service.on('error',()=>{broken=true});
}
function fetchValue(){
  return new Promise((resolve,reject)=>{
    if (broken || !service || service.threadId < 0) return reject();
    const timer = setTimeout(reject, 600);
    service.once('message',data=>{
      clearTimeout(timer);
      if(data===body) resolve(data); else reject();
    });
    service.postMessage(1);
  });
}
async function proxy(req,res) {
  const row=current;
  if(!row || row.dependency || req.method!=='GET' || req.url!=='/value' ||
      req.headers.host!=='127.0.0.1:18081' ||
      ['authorization','proxy-authorization','content-length','transfer-encoding'].some(k=>k in req.headers)){
    res.writeHead(400).end(); return;
  }
  row.dependency=true;
  const active=schedule.requests.includes(row.index);
  const reply=(status,value)=>res.writeHead(status,{'Content-Type':'application/json','Connection':'close'}).end(value);
  if(!active) return reply(200,await fetchValue());
  const at=elapsed();
  if(schedule.fault==='interruptedConnection') req.socket.destroy();
  else if(schedule.restoreService){
    if(service.threadId<0) throw Error();
    if(schedule.fault==='terminateService') await service.terminate();
    else await new Promise((resolve,reject)=>{
      service.once('exit',code=>code===0?resolve():reject());
      service.postMessage(0);
    });
    if(service.threadId!==-1) throw Error();
    service=null;
    reply(503,'{"unavailable":true}');
  }else if(schedule.delayMs){
    await pause(schedule.delayMs);
    reply(200,await fetchValue());
  }else if(schedule.fault==='malformedBody') reply(200,'{"value":');
  else reply(503,'{"unavailable":true}');
  row.activationMs=at;
}

function probe(ready,ms){
  return new Promise(resolve=>{
    let done=false;
    const finish=(kind,status=null)=>{
      if(done) return;
      done=true;
      clearTimeout(timer);
      resolve({kind,status});
    };
    const method=ready?'GET':config.method;
    const request=http.request({host,port:config.port,agent:false,method,
      headers:{'Content-Type':'application/json'},path:ready?config.readinessPath:config.path,
      maxHeaderSize:4096},res=>{
      const status=res.statusCode;
      let data='';
      res.on('error',()=>finish('interrupted'));
      res.on('data',chunk=>{
        data+=chunk.toString('latin1');
        if(data.length>1024){finish('invalid',status);res.destroy()}
      });
      res.on('end',()=>{
        if(status!==(ready?config.readinessStatus:config.expectedStatus)) finish('status',status);
        else if(!ready && config.assertion!=='statusOnly' && data!==(config.assertion==='ok'?'ok':body))
          finish('invalid',status);
        else finish('ok',status);
      });
    });
    const timer=setTimeout(()=>{finish('timeout');request.destroy()},ms);
    request.on('error',()=>finish('interrupted'));
    request.end(method==='POST'?body:undefined);
  });
}

function listeners(){
  const ports=new Set();
  for(const table of ['tcp','tcp6']){
    for(const line of fs.readFileSync('/proc/net/'+table,'ascii').trim().split('\n').slice(1)){
      const fields=line.trim().split(/\s+/);
      if(fields[3]!=='0A') continue;
      const [address,port]=fields[1].split(':');
      if(address!=='0100007F')return false;
      ports.add(parseInt(port,16));
    }
  }
  return ports.size===2 && ports.has(18081) && ports.has(config.port);
}

async function campaign(){
  if(process.getuid()!==65534 || fs.readdirSync('/sys/class/net').join()!=='lo') return 'isolation';
  console.error('HX:dependency');
  start(); await fetchValue();
  let pending;
  const server=http.createServer({maxHeaderSize:1024},(q,r)=>{
    const work=proxy(q,r).catch(()=>{broken=true;r.destroy()});
    if(current && current.dependency && !pending)pending=work;
  });
  server.maxConnections=2;
  await new Promise(resolve=>server.listen(18081,host,resolve));
  console.error('HX:application');
  const app=spawn(process.execPath,['--no-warnings','--v8-pool-size=1','/workspace/'+config.entry],
    {stdio:'ignore',env:{HOST:host,PORT:String(config.port),UV_THREADPOOL_SIZE:'1',
      [config.variable]:'http://127.0.0.1:18081/value'}});
  let alive=true;
  app.on('exit',()=>{alive=false});
  app.on('error',()=>{alive=false});
  console.error('HX:readiness');
  const deadline=elapsed()+config.readinessMs;
  while(elapsed()<deadline){
    if(!alive)return 'startupExit';
    if((await probe(true,Math.min(200,deadline-elapsed()))).kind==='ok')break;
    await pause(config.pollMs);
  }
  if(elapsed()>=deadline)return 'readinessTimeout';
  if(!listeners())return 'isolation';
  result.readyMs=elapsed();
  for(let index=1;index<=config.count;index++){
    await fetchValue();
    const positions=schedule.requests;
    console.error('HX:' + (!positions.length?'baseline':positions.includes(index)?'applying':index>positions.at(-1)?'recovery':'fault'));
    pending=null;
    const row=current={index,dependency:false,activationMs:null,removedMs:null};
    const before=row.startedMs=elapsed();
    Object.assign(row,await probe(false,config.requestMs));
    row.durationMs=elapsed()-before;
    current=null;
    await pending;
    if(!service)start();
    await fetchValue();
    if(row.activationMs!==null)row.removedMs=elapsed();
    row.alive=alive;
    result.rows.push(row);
    if(!alive)return 'applicationExit';
    if(!listeners())return 'isolation';
    if(!row.dependency)return 'missingDependency';
    if((!schedule.requests.length || index===1) && row.kind!=='ok')return 'baselineFailure';
  }
  return 'complete';
}
campaign().catch(()=>'infrastructure').then(reason=>{
  result.reason=reason;
  fs.writeSync(1,JSON.stringify(result));
  process.exit(0);
});
