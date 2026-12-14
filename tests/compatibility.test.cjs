// Tests for the helper's public report. Never use a real login or a personal profile.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const { decode } = require('./compatibility.cjs');
const passed = {state:'passed', checks:['verified','isolated','enabled','styles','popup'], issue:null, cleanup:true};

test('a complete result requires every step and a consistent exit status', () => {
  assert.deepEqual(decode(0, JSON.stringify(passed)), passed);
  for (const changes of [{checks:passed.checks.slice(0,4)}, {checks:passed.checks.slice().reverse()},
                         {issue:'timeout'}, {state:'partial'}, {unexpected:'ignored'}]) {
    assert.throws(() => decode(0, JSON.stringify({...passed, ...changes})));
  }
  assert.throws(() => decode(2, JSON.stringify(passed)));
  assert.throws(() => decode(null, ''));
});

test('errors and partial progress stay distinct, without printing raw output', () => {
  for (const r of [
    {state:'failed',checks:[],issue:'hash',cleanup:true},
    {state:'failed',checks:['verified'],issue:'extract',cleanup:true},
    {state:'failed',checks:[],issue:'folder',cleanup:null},
    {state:'partial',checks:['verified','isolated','enabled','popup'],issue:'styles',cleanup:false},
  ]) assert.deepEqual(decode(2, JSON.stringify(r)),r);
  assert.throws(() => decode(2, 'unexpected test output'), {message:'Invalid diagnostic report'});
  assert.throws(() => decode(2, JSON.stringify({...passed, issue:'unexpected test output', state:'failed'})),
                {message:'Invalid diagnostic report'});
});
