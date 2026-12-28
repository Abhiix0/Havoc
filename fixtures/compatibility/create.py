"""Create disposable native acceptance inputs, without downloading or installing code."""
import base64
import gzip
import hashlib
import io
import json
from pathlib import Path
import runpy
import tarfile
import tempfile
import zipfile


def write(path, data):
    if isinstance(data, dict):
        data = json.dumps(data, sort_keys=True).encode()
    path.write_bytes(data)
    return hashlib.sha256(data).hexdigest()


base = Path(tempfile.mkdtemp(prefix="havoc-compatibility-"))
print(base)
project = base / "python"
artifacts = base / "wheels"
project.mkdir()
artifacts.mkdir()
write(project / "subject.py", b"def eligible(n): return n >= 10\ndef bonus(n): return n + 1\n")
write(project / "test_subject.py", b"""import unittest
from example import BOUNDARY
from subject import eligible

class TestBoundary(unittest.TestCase):
    def test_boundary(self):
        self.assertTrue(eligible(BOUNDARY))
""")
fixture = runpy.run_path(str(Path(__file__).resolve().parents[2] /
                             "crates/havoc-core/tests/wheel_inspector_test.py"))["fixture"]
data = fixture(requires_child=False, module=b"BOUNDARY = 10\n")
buffer = io.BytesIO()
with zipfile.ZipFile(io.BytesIO(data)) as source, zipfile.ZipFile(buffer, "w") as output:
    for name in sorted(source.namelist()):
        member = zipfile.ZipInfo(name)
        member.create_system = 3
        output.writestr(member, source.read(name))
filename = "example-1.0-py3-none-any.whl"
write(artifacts / "havoc-wheels.lock.json", {
    "schema": 1, "manifest_sha256": write(project / "requirements.txt", b"example==1.0"),
    "wheels": [{"name": "example", "version": "1.0", "filename": filename,
                "sha256": write(artifacts / filename, buffer.getvalue())}]})

for profile in ["js", "ts", "npm"]:
    project = base / profile
    project.mkdir()
    ext, annotation = ("ts", ": number") if profile == "ts" else ("mjs", "")
    write(project / f"subject.{ext}", (
        f"export function eligible(n{annotation}) {{ return n >= 10; }}\n"
        f"export function bonus(n{annotation}) {{ return n + 1; }}\n").encode())
    helper = "import boundary from 'helper';" if profile == "npm" else "const boundary=10;"
    write(project / f"subject.test.{ext}", f"""import test from 'node:test';
import assert from 'node:assert/strict';
import {{eligible}} from './subject.{ext}';
{helper}
test('boundary', () => assert.equal(eligible(boundary), true));
""".encode())

artifacts = base / "tarballs"
artifacts.mkdir()
manifest = {"name": "app", "version": "1.0.0", "dependencies": {"helper": "1.0.0"}}
packages = {"": manifest}
mapping = []
for name, path, body, deps in [
    ("helper", "node_modules/helper", b"module.exports=require('child');", {"child": "1.0.0"}),
    ("child", "node_modules/helper/node_modules/child", b"module.exports=10;", {}),
]:
    package = {"name": name, "version": "1.0.0", "dependencies": deps}
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for leaf, content in [("index.js", body), ("package.json", json.dumps(package).encode())]:
            member = tarfile.TarInfo("package/" + leaf)
            member.size = len(content)
            archive.addfile(member, io.BytesIO(content))
    data = gzip.compress(buffer.getvalue(), mtime=0)
    packages[path] = {
        "version": "1.0.0", "dependencies": deps,
        "resolved": f"https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz",
        "integrity": "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()}
    filename = name + ".tgz"
    mapping.append({"path": path, "filename": filename, "sha256": write(artifacts / filename, data)})
write(artifacts / "havoc-npm.lock.json", {
    "schema": 1, "manifest_sha256": write(project / "package.json", manifest),
    "lock_sha256": write(project / "package-lock.json", {"lockfileVersion": 3, "packages": packages}),
    "tarballs": mapping})
