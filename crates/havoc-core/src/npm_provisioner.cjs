// Only forward the approved data frame. Never resolve or load a package.
const fs = require("node:fs");
const plan = JSON.parse(fs.readFileSync("/workspace/plan.json", "utf8"));
if (process.versions.node !== plan.version || process.platform !== "linux" || process.arch !== "x64")
  throw Error("Pinned Node runtime mismatch");
const data = fs.readFileSync("/workspace/payload.bin");
if (data.length > 8388608 || data.subarray(0, 8).toString() !== "HAVDEP01" ||
    data.subarray(8, 40).toString("hex") !== plan.input)
  throw Error("Unexpected payload frame");
process.stdout.write(data);
