import test from 'node:test';
import assert from 'node:assert/strict';
import {eligible} from './subject.mjs';
import boundary from 'helper';
test('boundary', () => assert.equal(eligible(boundary), true));
