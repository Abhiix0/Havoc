
# Appended to the trusted wheel inspector in the readonly workload snapshot.
if __name__ == "__main__":
    import json
    import platform
    import sys
    import tempfile
    from pathlib import Path

    inputs = Path("/workspace")
    with (inputs / "plan.json").open("rb") as control:
        raw = control.read(65537)
    if len(raw) > 65536:
        raise ValueError("Provisioning control exceeds its byte limit")
    plan = json.loads(raw)
    if (
        plan["python"] != platform.python_version()
        or platform.python_implementation() != "CPython"
        or sys.platform != "linux"
        or platform.machine() != "x86_64"
    ):
        raise ValueError("Provisioning runtime differs from the prepared plan")
    wheels = []
    total = 0
    if not 1 <= len(plan["wheels"]) <= 64:
        raise ValueError("Invalid offline wheel count")
    for wheel in plan["wheels"]:
        name, version = wheel["name"], wheel["version"]
        if not PACKAGE_NAME.fullmatch(name) or not re.fullmatch(VERSION, version):
            raise ValueError("Invalid offline wheel identity")
        filename = f"{name.replace('-', '_')}-{version}-py3-none-any.whl"
        with (inputs / filename).open("rb") as source:
            contents = source.read(min(MAX_FILE, 32 * 1024 * 1024 - total) + 1)
        total += len(contents)
        if len(contents) > MAX_FILE or total > 32 * 1024 * 1024:
            raise ValueError("Approved wheel data exceeds its limit")
        if hashlib.sha256(contents).hexdigest() != wheel["sha256"]:
            raise ValueError("Approved wheel identity differs from the prepared plan")
        wheels.append((name, version, contents))
    with tempfile.TemporaryDirectory(prefix="havoc-install-", dir="/tmp") as staging:
        install_verified_bundle(
            wheels, plan["roots"], plan["python"], bytes.fromhex(plan["input"]),
            Path(staging), sys.stdout.buffer,
        )
