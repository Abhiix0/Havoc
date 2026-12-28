use super::*;
use crate::{
    experiment::coordinator::Coordinator,
    isolation::{Docker, offline_python},
    project::ProjectRoot,
    registry::Registry,
};
use tokio::sync::watch;

pub(super) fn configuration(root: &ProjectRoot, entry: &str) -> Configuration {
    Configuration {
        project_id: root.project_id().unwrap(),
        entry: entry.into(),
        profile: Profile::from_entry(entry).unwrap(),
        port: 8080,
        variable: "DEPENDENCY_URL".into(),
        readiness_path: "/ready".into(),
        readiness_status: 200,
        readiness_ms: 3000,
        poll_ms: 50,
        path: "/".into(),
        method: Method::GET,
        expected_status: 200,
        assertion: Assertion::Value42,
        request_ms: 600,
        count: 5,
    }
}
#[tokio::test]
#[ignore = "requires both pinned images and Docker Desktop"]
async fn imported_http_isolation() {
    let (source, artifacts) = crate::dependency_lock::npm::tests::fixture();
    let folder = ProjectRoot::open(artifacts.path()).unwrap();
    let (_cancel, mut rx) = watch::channel(false);
    let js = r#"import http from 'node:http';
import fs from 'node:fs';
import assert from 'node:assert/strict';
import net from 'node:net';
assert.deepEqual(fs.readdirSync('/sys/class/net'),['lo']);
assert.equal(fs.existsSync('/var/run/docker.sock'),false);
assert.throws(()=>fs.appendFileSync(import.meta.filename,'x'));
assert.ok(fs.statfsSync('/tmp').blocks * fs.statfsSync('/tmp').bsize <= 16777216);
assert.equal(process.env.USERPROFILE,undefined);
for(const [host,port] of [['127.0.0.1',18082],['192.0.2.1',80],['192.168.65.254',80]]){
 await new Promise((resolve,reject)=>{
 const socket=net.connect({host,port},()=>reject(Error('unexpected route')));
 socket.on('error',()=>resolve(null));
 });
}
http.createServer((req,res)=>{
 if(req.url==='/ready'){res.end('ok');return;}
 http.get(process.env.DEPENDENCY_URL,{agent:false},r=>r.pipe(res)).on('error',()=>res.writeHead(500).end());
}).listen(Number(process.env.PORT),process.env.HOST);
"#;
    let python = r#"import os,urllib.request
from http.server import BaseHTTPRequestHandler,HTTPServer
class H(BaseHTTPRequestHandler):
 def do_GET(self):
  data=b'ok' if self.path=='/ready' else urllib.request.urlopen(os.environ['DEPENDENCY_URL']).read()
  self.send_response(200)
  self.end_headers()
  self.wfile.write(data)
HTTPServer((os.environ['HOST'],int(os.environ['PORT'])),H).serve_forever()
"#;
    for ext in ["py", "mjs", "ts", "npm", "timeout", "interrupt", "cancel"] {
        let temp = support::TestStore::new();
        let registry = Registry::open(temp.path()).unwrap();
        let docker = Docker::open(&registry).unwrap();
        let free = tempfile::tempdir().unwrap();
        let npm = ext == "npm";
        let dir = if npm { source.path() } else { free.path() };
        let entry = match ext {
            "py" | "timeout" | "cancel" | "interrupt" => "app.py",
            "ts" => "app.ts",
            _ => "app.mjs",
        };
        let script = match ext {
            "npm" => format!(
                "import helper from 'helper';import {{createRequire}} from 'node:module';assert.equal(helper,10);assert.throws(()=>fs.appendFileSync(createRequire(import.meta.url).resolve('helper'),'x'));\n{js}"
            ),
            "py" => python.into(),
            "timeout" | "cancel" => "import time;time.sleep(10)".into(),
            "ts" => format!("const n: number = 10;\n{js}"),
            _ => js.into(),
        };
        std::fs::write(dir.join(entry), &script).unwrap();
        let root = ProjectRoot::open(dir).unwrap();
        let ready = if npm {
            let offline_python::Preparation::ApprovalRequired(p) =
                offline_python::prepare_npm(&docker, &registry, &root, &folder, &rx)
                    .await
                    .unwrap()
            else {
                panic!()
            };
            let result = p
                .authorize()
                .unwrap()
                .start(&docker, &registry, rx.clone())
                .await;
            assert!(result.cleanup_verified, "{result:?}");
            let offline_python::Preparation::Ready(ready) =
                offline_python::prepare_npm(&docker, &registry, &root, &folder, &rx)
                    .await
                    .unwrap()
            else {
                panic!()
            };
            Some(ready)
        } else {
            None
        };
        let mut c = configuration(&root, entry);
        if ext == "timeout" {
            c.readiness_ms = 300;
        }
        let plan = Coordinator::prepare_application(
            &registry,
            &root,
            c,
            Fault::Latency,
            ready
                .as_ref()
                .map(|r| r.runner(crate::unittest::Discovery::ProjectRoot, &folder)),
            None,
        )
        .unwrap();
        let auth = RuntimeAuthorizations::default();
        auth.record_native_approval(plan.plan()).unwrap();
        let permit = auth.consume(plan.plan()).unwrap();
        let result = {
            let run = docker.execute_runtime_stage(
                &registry,
                &plan,
                &permit,
                false,
                permit.deadline(),
                &mut rx,
            );
            tokio::pin!(run);
            if ext == "cancel" || ext == "interrupt" {
                tokio::select! {
                    result=&mut run=>panic!("{result:?}"),
                    ()=async{while !registry.pending().unwrap().iter().any(|r|r.stage==crate::registry::Stage::Running){tokio::time::sleep(std::time::Duration::from_millis(15)).await;}}=>{}
                }
                if ext == "cancel" {
                    _cancel.send_replace(true);
                }
            }
            if ext == "interrupt" {
                None
            } else {
                Some(run.await)
            }
        };
        let Some(result) = result else {
            drop(docker);
            drop(registry);
            let reopened = Registry::open(temp.path()).unwrap();
            let blockers = Coordinator::default().reconcile(&reopened).await.unwrap();
            assert!(blockers.is_empty(), "{blockers:?}");
            assert!(reopened.pending().unwrap().is_empty());
            continue;
        };
        println!("{ext} {result:?}");
        if !result.cleanup_verified || plan.discard(&registry).is_err() {
            panic!("registry retained at {:?}", temp.path())
        }
        assert_eq!(std::fs::read_to_string(dir.join(entry)).unwrap(), script);
        assert!(registry.pending().unwrap().is_empty());
        if ext == "cancel" {
            assert_eq!(result.outcome, crate::isolation::Outcome::Cancelled);
            continue;
        }
        let evidence: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
        assert_eq!(
            evidence["reason"],
            if ext == "timeout" {
                "readinessTimeout"
            } else {
                "complete"
            }
        );
    }
}

pub(super) mod support {
    use crate as havoc_core;
    include!("../tests/support/mod.rs");
}
