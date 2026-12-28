"""Tests only engine-owned code and generated archive data."""

import base64
import hashlib
import io
import stat
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from wheel_inspector import (
    BundleInventory,
    inspect_bundle,
    inspect_wheel,
    install_verified_bundle,
    verify_dependency_closure,
)


INFO = "example-1.0.dist-info"


def fixture(extra=(), tag="py3-none-any", corrupt_record=False, requires_child=True,
            module=b"raise RuntimeError('must never execute')"):
    metadata = b"Metadata-Version: 2.1\nName: example\nVersion: 1.0\nRequires-Python: >=3.10\n"
    if requires_child:
        metadata += b"Requires-Dist: child (==1.0)\n"
    entries = [
        ("example/__init__.py", module),
        (f"{INFO}/METADATA", metadata),
        (f"{INFO}/WHEEL", f"Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: {tag}\n".encode()),
        *extra,
    ]
    record = []
    for entry, data in entries:
        digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()
        path = entry.filename if isinstance(entry, zipfile.ZipInfo) else entry
        record.append(f"{path},sha256={digest},{len(data)}")
    if corrupt_record:
        record.pop(0)
    record.append(f"{INFO}/RECORD,,")
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w", zipfile.ZIP_DEFLATED) as archive:
        for entry, data in entries:
            archive.writestr(entry, data)
        archive.writestr(f"{INFO}/RECORD", "\n".join(record))
    return stream.getvalue()


class WheelInspectorTests(unittest.TestCase):
    def test_inspects_metadata_without_importing_package_code(self):
        self.assertEqual(
            inspect_wheel(fixture(), "example", "1.0"),
            {"requires_dist": ["child (==1.0)"], "requires_python": ">=3.10"},
        )

    def test_rejects_unsafe_paths_hooks_native_files_and_case_aliases(self):
        for path in ("../escape.py", "demo:x.py", "boot.pth", "x/sitecustomize.py", "native.so", "EXAMPLE/other.py"):
            with self.subTest(path=path), self.assertRaises(ValueError):
                inspect_wheel(fixture([(path, b"unsafe data")]), "example", "1.0")
        link = zipfile.ZipInfo("example/link.py")
        link.create_system = 3
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        with self.assertRaisesRegex(ValueError, "Non-regular"):
            inspect_wheel(fixture([(link, b"target.py")]), "example", "1.0")

    def test_rejects_incompatible_metadata_and_incomplete_record(self):
        for contents in (fixture(tag="cp311-cp311-win_amd64"), fixture(corrupt_record=True)):
            with self.assertRaises(ValueError):
                inspect_wheel(contents, "example", "1.0")

    def test_rejects_expansion_before_reading_large_member(self):
        with self.assertRaisesRegex(ValueError, "Expanded wheel"):
            inspect_wheel(fixture([("large.txt", b"x" * (8 * 1024 * 1024 + 1))]), "example", "1.0")

    def test_inventory_rejects_cross_wheel_aliases_and_aggregate_expansion(self):
        for path in ("example/module.py", "Example/other.py", "example/module.py/child"):
            inventory = BundleInventory()
            inventory.reserve("example/module.py", 1)
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "Conflicting paths"):
                inventory.reserve(path, 1)
        inventory = BundleInventory()
        for index in range(4):
            inventory.reserve(f"package/{index}", 8 * 1024 * 1024)
        with self.assertRaisesRegex(ValueError, "bundle exceeds"):
            inventory.reserve("package/extra", 1)

    def test_static_markers_are_evaluated_for_the_verified_target(self):
        def verify(edge):
            return verify_dependency_closure(["parent==1"], {
                "parent": ("1", {"requires_dist": [edge], "requires_python": None})
            }, "3.12.16")
        for inactive in ["extra == 'testing'", "sys_platform == 'win32'",
                         'python_version < "3.11"', "python_full_version >= '3.12.17'"]:
            verify("child>=1; " + inactive)
        for active in ["os_name == 'posix'", "extra != 'doc'", "python_version == '3.12'",
                       "python_full_version > '3.12.15'", "platform_machine == 'x86_64'",
                       "implementation_name == 'cpython' and platform_system == 'Linux'"]:
            with self.subTest(active=active), self.assertRaisesRegex(ValueError, "missing for dependency child"):
                verify("child; " + active)
        for invalid in ["unknown == 'test'", "__import__('os')", "extra == 'doc' and bad == 'x'",
                        "python_version < '3.12rc1'", "os_name <= 'posix'", "", "extra == 'x' or True"]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                verify("child; " + invalid)
        with self.assertRaises(ValueError):
            verify("child @ https://invalid; extra == 'doc'")

    def test_bundle_requires_transitive_dependencies(self):
        with self.assertRaisesRegex(ValueError, "missing for dependency child"):
            inspect_bundle([("example", "1.0", fixture())], ["example==1.0"], "3.14.0")

    def test_installer_streams_deterministic_binary_records_without_importing_wheel(self):
        artifacts = [("example", "1.0", fixture([("example/binary", b"\x00\xff")], requires_child=False))]
        identity = bytes(range(32))
        roots = ["example==1.0"]
        results = []
        for _ in range(2):
            with tempfile.TemporaryDirectory() as staging:
                output = io.BytesIO()
                install_verified_bundle(artifacts, roots, "3.14.0", identity, Path(staging), output)
                results.append(output.getvalue())
        self.assertEqual(results[0], results[1])
        bundle = io.BytesIO(results[0])
        self.assertEqual(bundle.read(40), b"HAVDEP01" + identity)
        for path, (size, digest) in inspect_bundle(artifacts, roots, "3.14.0").items():
            name_size = int.from_bytes(bundle.read(2), "little")
            self.assertEqual(bundle.read(name_size), path.encode("ascii"))
            self.assertEqual(int.from_bytes(bundle.read(8), "little"), size)
            self.assertEqual(hashlib.sha256(bundle.read(size)).hexdigest(), digest)
        self.assertEqual(bundle.read(), b"")

    def test_checks_manifest_pins_transitive_closure_and_python_version(self):
        parent = inspect_wheel(fixture(), "example", "1.0")
        child = {"requires_dist": [], "requires_python": None}
        wheels = {"example": ("1.0", parent)}
        with self.assertRaisesRegex(ValueError, "missing for dependency child"):
            verify_dependency_closure(["example==1.0"], wheels, "3.14.0")
        wheels["child"] = ("2.0", child)
        with self.assertRaisesRegex(ValueError, "does not satisfy dependency child"):
            verify_dependency_closure(["example==1.0"], wheels, "3.14.0")
        wheels["child"] = ("1.0", child)
        verify_dependency_closure(["example==1.0"], wheels, "3.14.0")
        with self.assertRaisesRegex(ValueError, "incompatible with the selected Python"):
            verify_dependency_closure(["example==1.0"], wheels, "3.9.0")
        with self.assertRaisesRegex(ValueError, "does not satisfy dependency example"):
            verify_dependency_closure(["example==2.0"], wheels, "3.14.0")
        with self.assertRaisesRegex(ValueError, "unique exact pins"):
            verify_dependency_closure(["example>=1.0"], wheels, "3.14.0")


if __name__ == "__main__":
    unittest.main()
