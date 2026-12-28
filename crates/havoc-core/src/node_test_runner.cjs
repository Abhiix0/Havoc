// The file list is derived by Rust from the verified snapshot.
const { AssertionError } = require('node:assert');
const { run } = require('node:test');
const { relative } = require('node:path');
const files = JSON.parse(process.argv[1]);
const cases = new Map();
let invalid = false;
let summary;
const stream = run({
  files: files.map(file => '/workspace/' + file),
  concurrency: 1,
  isolation: 'none',
});
stream.on('test:summary', data => {
  if (!data.file) { if (summary) invalid = true; summary = data; }
});
function record(data, success) {
  if (data.nesting !== 0 || data.details?.type !== 'test' || !data.file ||
      !/^[a-zA-Z0-9_. ()-]{1,90}$/.test(data.name)) {
    invalid = true;
    return;
  }
  const file = relative('/workspace', data.file);
  const id = file + '::' + data.name;
  if (!files.includes(file) || id.length > 160 || cases.has(id) || cases.size >= 64) {
    invalid = true;
    return;
  }
  const err = data.details.error;
  const assertion = err?.failureType === 'testCodeFailure' && err.cause instanceof AssertionError && err.cause.code === 'ERR_ASSERTION';
  const outcome = data.skip ? 'skipped' : data.todo ? 'expectedFailure' :
    success ? 'passed' : assertion ? 'assertionFailure' : 'error';
  cases.set(id, outcome);
}
stream.on('test:pass', data => record(data, true));
stream.on('test:fail', data => record(data, false));
stream.on('error', () => { invalid = true; });
stream.on('end', () => {
  const discovered = [...cases.keys()].sort();
  const executed = discovered.map(id => [id, cases.get(id)]);
  const failures = executed.filter(([, value]) => value === 'assertionFailure' || value === 'error');
  if (!summary || summary.counts.tests !== cases.size || summary.counts.failed !== failures.length ||
      summary.counts.cancelled || summary.counts.suites || summary.success !== (failures.length === 0) ||
      !files.every(file => discovered.some(id => id.startsWith(file + '::')))) invalid = true;
  const status = invalid ? 'incomplete' : 'complete';
  const frame = 'HAVOC_NODE_TEST_V1:' + JSON.stringify({ status, discovered, executed }) + '\n';
  if (Buffer.byteLength(frame) <= 16384) process.stdout.write(frame);
});
stream.resume();
