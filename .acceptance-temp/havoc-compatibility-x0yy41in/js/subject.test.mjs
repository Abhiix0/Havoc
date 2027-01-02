import test from 'node:test';
import assert from 'node:assert/strict';
import {eligible} from './subject.mjs';
const boundary=10;
test('boundary', () => assert.equal(eligible(boundary), true));
