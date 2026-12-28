"""Generate disposable X08 HTTP projects using only the existing local fixture artifacts."""
from pathlib import Path
import runpy

here = Path(__file__).resolve().parent
base = runpy.run_path(str(here / "create.py"))["base"]
python = (here / "server.py").read_bytes()
node = (here / "server.mjs").read_bytes()
(base / "stdlib").mkdir()
(base / "stdlib" / "server.py").write_bytes(python)
(base / "python" / "server.py").write_bytes(
    b"from example import BOUNDARY\nassert BOUNDARY == 10\n" + python)
(base / "js" / "server.mjs").write_bytes(node)
(base / "ts" / "server.ts").write_bytes(
    node.replace(b"const value =", b"const value: string ="))
(base / "npm" / "server.mjs").write_bytes(
    b"import helper from 'helper';\nif (helper !== 10) throw Error();\n" + node)
