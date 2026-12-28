"""Inspect wheel data using stdlib only. Never imports or extracts package code."""

import base64
import csv
import hashlib
import io
import re
import stat
import zipfile
from email.parser import BytesHeaderParser
from email.policy import strict


MAX_ENTRIES = 512
MAX_FILE = 8 * 1024 * 1024
MAX_EXPANDED = 32 * 1024 * 1024
MAX_METADATA = 128 * 1024
MAX_BUNDLE_ENTRIES = 2048
PATH_COMPONENT = re.compile(r"[A-Za-z0-9_. -]{1,120}\Z")
DOS_DEVICE = re.compile(r"(?:aux|con|nul|prn|com[0-9]|lpt[0-9])\Z")
PACKAGE_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
VERSION = r"(?:0|[1-9][0-9]{0,7})(?:\.(?:0|[1-9][0-9]{0,7})){0,7}"
COMPARISON = re.compile(rf"(==|!=|>=|<=|>|<)\s*({VERSION})\Z")


def _validate_path(path):
    if len(path) > 512:
        raise ValueError("Wheel path exceeds the supported length")
    parts = path.split("/")
    if len(parts) > 16:
        raise ValueError("Wheel path exceeds the supported depth")
    for part in parts:
        if (
            not PATH_COMPONENT.fullmatch(part)
            or part.endswith((".", " "))
            or DOS_DEVICE.fullmatch(part.split(".")[0].rstrip().lower())
        ):
            raise ValueError("Unsafe wheel path")
    lower = path.lower()
    if lower.endswith((".pth", ".pyd", ".so", ".dll", ".dylib", ".pyc", ".pyo")) or parts[
        -1
    ].lower() in ("sitecustomize.py", "usercustomize.py"):
        raise ValueError("Wheel contains unsupported startup or native code files")
    if any(part.lower().endswith(".data") for part in parts):
        raise ValueError("Wheel installation schemes are outside this subset")


def inspect_wheel(contents, name, version, *, inventory=None):
    """Return declared requirements and Python constraint from a checked archive.

    A caller must still verify the archive's external identity, evaluate these
    requirements against the target runtime, and validate the resolved graph.
    """
    if len(contents) > MAX_FILE:
        raise ValueError("Compressed wheel exceeds the file limit")
    dist_info = f"{name.replace('-', '_')}-{version}.dist-info"
    meta_paths = {f"{dist_info}/{leaf}" for leaf in ("WHEEL", "METADATA", "RECORD")}
    sizes_and_hashes = {}
    metadata = {}
    directories = set()
    files = set()
    spellings = {}
    explicit_entries = set()
    declared_size = 0
    with zipfile.ZipFile(io.BytesIO(contents)) as wheel:
        entries = wheel.infolist()
        if not 0 < len(entries) <= MAX_ENTRIES:
            raise ValueError("Wheel entry count outside the supported range")
        for entry in entries:
            path = entry.orig_filename
            directory = entry.is_dir()
            if path != entry.filename or entry.flag_bits & 1:
                raise ValueError("Malformed or encrypted wheel entry")
            if directory:
                path = path.removesuffix("/")
            _validate_path(path)
            if path.split("/")[0].lower().endswith(".dist-info") and not (
                path == dist_info or path.startswith(dist_info + "/")
            ):
                raise ValueError("Unexpected wheel metadata directory")
            mode = stat.S_IFMT(entry.external_attr >> 16)
            if mode not in (0, stat.S_IFDIR if directory else stat.S_IFREG):
                raise ValueError("Non-regular wheel entry")
            if entry.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
                raise ValueError("Unsupported wheel compression")
            normalized = path.lower()
            components = path.split("/")
            ancestors = ["/".join(components[:i]) for i in range(1, len(components))]
            for item in [*ancestors, path]:
                if spellings.setdefault(item.lower(), item) != item:
                    raise ValueError("Inconsistent wheel path spelling")
            if normalized in explicit_entries:
                raise ValueError("Duplicate wheel entry")
            explicit_entries.add(normalized)
            parents = {item.lower() for item in ancestors}
            if normalized in files or parents & files:
                raise ValueError("Conflicting wheel paths")
            directories.update(parents)
            if directory:
                if entry.file_size:
                    raise ValueError("Non-empty wheel directory entry")
                directories.add(normalized)
                continue
            if normalized in directories:
                raise ValueError("Conflicting wheel paths")
            files.add(normalized)
            limit = MAX_METADATA if path in meta_paths else MAX_FILE
            declared_size += entry.file_size
            if entry.file_size > limit or declared_size > MAX_EXPANDED:
                raise ValueError("Expanded wheel exceeds the size limit")
            if inventory is not None:
                inventory.reserve(path, entry.file_size)
            with wheel.open(entry) as member:
                data = member.read(entry.file_size + 1)
            if len(data) != entry.file_size:
                raise ValueError("Wheel entry size differs from archive metadata")
            sha256 = hashlib.sha256(data)
            if inventory is not None:
                inventory.files[path] = (len(data), sha256.hexdigest())
            digest = base64.urlsafe_b64encode(sha256.digest()).rstrip(b"=").decode("ascii")
            sizes_and_hashes[path] = (len(data), "sha256=" + digest)
            if path in meta_paths:
                metadata[path] = data

    if metadata.keys() != meta_paths:
        raise ValueError("Required wheel metadata is missing")
    record_path = f"{dist_info}/RECORD"
    recorded = set()
    for row in csv.reader(io.StringIO(metadata[record_path].decode("utf-8")), strict=True):
        if len(row) != 3:
            raise ValueError("Malformed wheel record")
        path, digest, size = row
        if path in recorded or path not in sizes_and_hashes:
            raise ValueError("Unexpected or duplicate wheel record")
        recorded.add(path)
        expected_size, expected_hash = sizes_and_hashes[path]
        if path == record_path:
            valid = not digest and not size
        else:
            valid = digest == expected_hash and size == str(expected_size)
        if not valid:
            raise ValueError("Wheel record integrity mismatch")
    if recorded != sizes_and_hashes.keys():
        raise ValueError("Incomplete wheel record")

    headers = BytesHeaderParser(policy=strict)
    wheel_headers = headers.parsebytes(metadata[f"{dist_info}/WHEEL"])
    package_headers = headers.parsebytes(metadata[f"{dist_info}/METADATA"])
    if (
        wheel_headers.get_all("Wheel-Version") != ["1.0"]
        or wheel_headers.get_all("Root-Is-Purelib") != ["true"]
        or wheel_headers.get_all("Tag") != ["py3-none-any"]
    ):
        raise ValueError("Unsupported wheel metadata or compatibility tag")
    declared_names = package_headers.get_all("Name", [])
    if (
        len(declared_names) != 1
        or re.sub(r"[-_.]+", "-", declared_names[0]).lower() != name
        or package_headers.get_all("Version") != [version]
    ):
        raise ValueError("Wheel package identity differs from the lock")
    constraints = package_headers.get_all("Requires-Python", [])
    if len(constraints) > 1:
        raise ValueError("Ambiguous Python version constraint")
    return {
        "requires_dist": list(package_headers.get_all("Requires-Dist", [])),
        "requires_python": constraints[0] if constraints else None,
    }


class BundleInventory:
    """Per-inspection accounting. Keep the inventory only after all checks pass."""

    def __init__(self):
        self.files = {}
        self.paths = {}
        self.expanded = 0

    def reserve(self, path, size):
        if len(self.files) >= MAX_BUNDLE_ENTRIES or size > MAX_EXPANDED - self.expanded:
            raise ValueError("Expanded wheel bundle exceeds its limit")
        parts = path.split("/")
        for end in range(1, len(parts) + 1):
            prefix = "/".join(parts[:end])
            identity = (prefix, end == len(parts))
            key = prefix.lower()
            previous = self.paths.get(key)
            if previous is not None and (previous != identity or identity[1]):
                raise ValueError("Conflicting paths across approved wheels")
            self.paths[key] = identity
        self.expanded += size


def inspect_bundle(artifacts, roots, python_version):
    """Inspect hash-verified wheel bytes without importing any of their contents."""
    inventory = BundleInventory()
    wheels = {}
    compressed = 0
    for name, version, contents in artifacts:
        compressed += len(contents)
        if len(wheels) >= 64 or compressed > 32 * 1024 * 1024:
            raise ValueError("Compressed wheel bundle exceeds its limit")
        if name in wheels:
            raise ValueError("Duplicate wheel package")
        wheels[name] = (version, inspect_wheel(contents, name, version, inventory=inventory))
    verify_dependency_closure(roots, wheels, python_version)
    return dict(sorted(inventory.files.items()))


def install_verified_bundle(artifacts, roots, python_version, identity, staging, output):
    """Install ordinary, verified wheel files without invoking package hooks.

    The caller owns staging and must enforce its filesystem quota. The receiving
    engine must independently verify the framed output against approved inputs.
    """
    if len(identity) != 32:
        raise ValueError("Malformed provisioning identity")
    expected = inspect_bundle(artifacts, roots, python_version)
    for _, _, contents in artifacts:
        with zipfile.ZipFile(io.BytesIO(contents)) as wheel:
            for entry in wheel.infolist():
                if entry.is_dir():
                    continue
                path = entry.filename
                size, digest = expected[path]
                destination = staging / path
                destination.parent.mkdir(parents=True, exist_ok=True)
                hasher = hashlib.sha256()
                remaining = size
                with wheel.open(entry) as source, destination.open("xb") as target:
                    while remaining:
                        chunk = source.read(min(remaining, 8192))
                        if not chunk:
                            raise ValueError("Incomplete dependency file")
                        target.write(chunk)
                        hasher.update(chunk)
                        remaining -= len(chunk)
                    if source.read(1) or hasher.hexdigest() != digest:
                        raise ValueError("Dependency file changed during installation")
    output.write(b"HAVDEP01")
    output.write(identity)
    for path, (size, _) in expected.items():
        name = path.encode("ascii")
        output.write(len(name).to_bytes(2, "little"))
        output.write(name)
        output.write(size.to_bytes(8, "little"))
        with (staging / path).open("rb") as source:
            remaining = size
            while remaining:
                chunk = source.read(min(remaining, 8192))
                if not chunk:
                    raise ValueError("Incomplete staged dependency file")
                output.write(chunk)
                remaining -= len(chunk)
            if source.read(1):
                raise ValueError("Staged dependency file grew during transfer")
    output.flush()


def _version(value):
    if not re.fullmatch(VERSION, value):
        raise ValueError("Unsupported numeric release version")
    numbers = tuple(map(int, value.split(".")))
    return numbers + (0,) * (8 - len(numbers))


def _constraints(text):
    text = text.strip()
    if text.startswith("(") and text.endswith(")"):
        text = text[1:-1].strip()
    if not text or len(text) > 256:
        raise ValueError("Missing or oversized version constraint")
    comparisons = []
    for token in text.split(","):
        match = COMPARISON.fullmatch(token.strip())
        if not match:
            raise ValueError("Unsupported version constraint in offline wheel set")
        comparisons.append((match[1], _version(match[2])))
    return comparisons


def _satisfies(version, comparisons):
    operators = {
        "==": lambda left, right: left == right,
        "!=": lambda left, right: left != right,
        ">=": lambda left, right: left >= right,
        "<=": lambda left, right: left <= right,
        ">": lambda left, right: left > right,
        "<": lambda left, right: left < right,
    }
    return all(operators[operator](version, target) for operator, target in comparisons)


# The installer independently checks CPython, Linux, architecture and exact
# interpreter version before this graph is evaluated. No host environment data.
_MARKER = re.compile(
    r"""([a-z_]+)\s*(==|!=|>=|<=|>|<)\s*(['"])([A-Za-z0-9_.-]{0,64})\3"""
)


def _active_marker(expression, runtime):
    values = {
        "extra": "", "sys_platform": "linux", "os_name": "posix",
        "platform_system": "Linux", "platform_machine": "x86_64",
        "implementation_name": "cpython", "platform_python_implementation": "CPython",
    }
    terms = re.split(r"\s+and\s+", expression.strip())
    if len(terms) > 8:
        raise ValueError("Too many marker conditions")
    active = True
    for term in terms:
        match = _MARKER.fullmatch(term)
        if not match:
            raise ValueError("Unsupported environment marker expression")
        key, op, _, target = match.groups()
        if key in ("python_version", "python_full_version"):
            version = runtime if key == "python_full_version" else runtime[:2] + (0,) * 6
            matched = _satisfies(version, [(op, _version(target))])
        elif key in values and op in ("==", "!="):
            matched = (values[key] == target) == (op == "==")
        else:
            raise ValueError("Unsupported environment marker comparison")
        # Validate every term, including those following a false condition.
        active = active and matched
    return active


def _requirement(text, runtime=None):
    if len(text) > 256 or any(char in text for char in "[]@/\\"):
        raise ValueError("Extras and direct wheel requirements are unsupported")
    requirement, separator, marker = text.partition(";")
    match = PACKAGE_NAME.match(requirement.strip())
    if not match:
        raise ValueError("Invalid wheel requirement name")
    name = re.sub(r"[-_.]+", "-", match[0]).lower()
    tail = match.string[match.end():].strip()
    constraints = _constraints(tail) if tail else []
    if separator:
        if runtime is None:
            raise ValueError("Root pins cannot contain markers")
        if not _active_marker(marker, runtime):
            return None
    return name, constraints


def verify_dependency_closure(roots, wheel_metadata, python_version):
    """Validate a pinned graph in the supported numeric-version, static marker subset.

    roots are exact requirements supplied by the manifest parser. The wheel
    metadata mapping contains name -> (locked version, inspect_wheel result).
    python_version comes from the selected, verified runtime.
    """
    if not 0 < len(roots) <= 64 or len(wheel_metadata) > 64:
        raise ValueError("Dependency graph exceeds the supported package bounds")
    runtime = _version(python_version)
    if runtime[0] != 3:
        raise ValueError("Only Python 3 is supported by this wheel subset")
    todo = []
    root_names = set()
    for root in roots:
        name, comparisons = _requirement(root)
        if len(comparisons) != 1 or comparisons[0][0] != "==" or name in root_names:
            raise ValueError("The dependency manifest requires unique exact pins")
        root_names.add(name)
        todo.append((name, comparisons))

    reached = set()
    while todo:
        name, comparisons = todo.pop()
        if name not in wheel_metadata:
            raise ValueError(f"Locked wheel missing for dependency {name}")
        version, metadata = wheel_metadata[name]
        if not _satisfies(_version(version), comparisons):
            raise ValueError(f"Locked version does not satisfy dependency {name}")
        if name in reached:
            continue
        reached.add(name)
        constraint = metadata["requires_python"]
        if constraint is not None and not _satisfies(runtime, _constraints(constraint)):
            raise ValueError(f"Wheel {name} is incompatible with the selected Python version")
        requirements = metadata["requires_dist"]
        if len(requirements) > 64:
            raise ValueError("Wheel declares too many dependencies")
        for requirement in requirements:
            edge = _requirement(requirement, runtime)
            if edge is not None:
                todo.append(edge)
    if reached != wheel_metadata.keys():
        raise ValueError("The offline lock includes unused artifacts")
