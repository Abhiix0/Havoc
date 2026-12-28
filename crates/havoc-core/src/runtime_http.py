
# Runs after the shared loopback proxy definitions under Python isolated mode.

config, schedule, packages = json.loads(sys.argv[1])
epoch = time.monotonic()
cancel = threading.Event()


def elapsed():
    return int((time.monotonic() - epoch) * 1000)


class PrivateService(object):
    """Only the proxy owns the other end of this socket pair."""
    process = None

    def start(self):
        if self.process is not None:
            raise RuntimeError()
        self.channel, peer = socket.socketpair()
        self.channel.settimeout(0.6)
        with peer:
            self.process = subprocess.Popen(
                [sys.executable, "-I", "-B", "-c",
                 "import socket,sys\ns=socket.socket(fileno=int(sys.argv[1]))\n"
                 "while s.recv(1): s.sendall(b'{\"value\":42}')", str(peer.fileno())],
                pass_fds=(peer.fileno(),), env={}, stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.fetch()

    def fetch(self):
        if self.process is None or self.process.poll() is not None:
            raise RuntimeError()
        self.channel.sendall(b"?")
        if self.channel.recv(128) != BODY:
            raise RuntimeError()
        return 200, BODY

    def stop(self, force=False):
        if self.process is None or self.process.poll() is not None:
            raise RuntimeError()
        if force:
            self.process.kill()
        else:
            self.process.terminate()
        self.process.wait(timeout=0.5)
        self.channel.close()
        self.process = None


def expire(*_):
    raise TimeoutError()


def probe(ready, timeout):
    port = config["port"]
    conn = http.client.HTTPConnection(LOOPBACK, port, timeout=timeout)
    try:
        signal.setitimer(signal.ITIMER_REAL, max(timeout, 0.001))
        method = "GET" if ready else config["method"]
        conn.request(method, config["readinessPath" if ready else "path"],
                     b'{"value":42}' if method == "POST" else None,
                     {"Connection": "close", "Content-Type": "application/json"})
        with conn.getresponse() as response:
            body = response.read(1025)
            status = response.status
            if len(body) > 1024:
                return "invalid", status
            if status != config["readinessStatus" if ready else "expectedStatus"]:
                return "status", status
            if not ready and config["assertion"] != "statusOnly":
                expected = BODY if config["assertion"] == "value42" else b"ok"
                if body != expected:
                    return "invalid", status
            return "ok", status
    except TimeoutError:
        return "timeout", None
    except (OSError, http.client.HTTPException):
        return "interrupted", None
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        conn.close()


def listeners():
    ports = set()
    for table in ("tcp", "tcp6"):
        with open("/proc/net/" + table, encoding="ascii") as f:
            for line in f.readlines()[1:]:
                fields = line.split()
                if fields[3] == "0A":
                    host, port = fields[1].split(":")
                    if host != "0100007F":
                        return False
                    ports.add(int(port, 16))
    return ports == {PROXY_PORT, config["port"]}


def campaign():
    if set(os.listdir("/sys/class/net")) != {"lo"} or os.getuid() != 65534:
        return "isolation"
    print('HX:dependency',file=sys.stderr,flush=True)
    signal.signal(signal.SIGALRM, expire)
    service = PrivateService()
    service.start()
    server = LocalServer((LOOPBACK, PROXY_PORT), Proxy)
    state = server.state = dict(service=service, fetch=service.fetch, epoch=epoch,
        budget=0, count=0, events=[], fault=schedule["fault"], schedule=[],
        delay=schedule["delayMs"]/1000, cancel=cancel)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = {"PORT": str(config["port"]), "HOST": LOOPBACK,
           config["variable"]: f"http://{LOOPBACK}:{PROXY_PORT}{ROUTE}"}
    launch = ("import sys,runpy,os;sys.path.insert(0,'/workspace');"
              "sys.path.insert(0,os.path.dirname(sys.argv[1]));"
              + ("sys.path.append('/dependencies');" if packages else "")
              + "runpy.run_path(sys.argv[1],run_name='__main__')")
    print('HX:application',file=sys.stderr,flush=True)
    app = subprocess.Popen([sys.executable, "-I", "-B", "-c", launch, "/workspace/"+config["entry"]],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    print('HX:readiness',file=sys.stderr,flush=True)
    deadline = elapsed()+config["readinessMs"]
    while elapsed() < deadline:
        if app.poll() is not None:
            return "startupExit"
        if probe(True, min(0.2, (deadline-elapsed()+1)/1000))[0] == "ok":
            break
        time.sleep(config["pollMs"]/1000)
    if elapsed() >= deadline:
        return "readinessTimeout"
    if not listeners():
        return "isolation"
    result["readyMs"] = elapsed()
    for index in range(1, config["count"]+1):
        service.fetch()
        positions = schedule['requests']
        phase = 'baseline' if not positions else 'applying' if index in positions else 'recovery' if index > positions[-1] else 'fault'
        print('HX:'+phase,file=sys.stderr,flush=True)
        state.update(count=index-1, budget=index, schedule=schedule["requests"], events=[])
        start = elapsed()
        kind, status = probe(False, config["requestMs"]/1000)
        duration = elapsed()-start
        state["budget"] = 0
        if schedule["delayMs"] and index in schedule["requests"]:
            time.sleep(schedule["delayMs"]/1000 + 0.02)
        event = state["events"][0] if state["events"] else None
        state["schedule"] = []
        if service.process is None:
            service.start()
        service.fetch()
        alive = app.poll() is None
        result["rows"].append(dict(index=index, kind=kind, status=status, startedMs=start,
            durationMs=duration, alive=alive, dependency=event is not None,
            activationMs=event["at"] if event and event["state"]=="activated" else None,
            removedMs=elapsed() if event and event["state"]=="activated" else None))
        if alive and not listeners():
            return "isolation"
        if not alive:
            return "applicationExit"
        if not event or event["state"] in ("scheduled","failed"):
            return "missingDependency"
        if not schedule["requests"] and kind != "ok":
            return "baselineFailure"
        if index == 1 and kind != "ok":
            return "baselineFailure"
    return "complete"


result = {"rows": [], "readyMs": None}
try:
    result["reason"] = campaign()
except Exception:
    result["reason"] = "infrastructure"
print(json.dumps(result, separators=(",", ":")), flush=True)
