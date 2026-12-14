// Run only the signed-out check in the actual Windows executable.
// Example: node tests/compatibility.cjs "C:\Apps\Sub Search\Sub Search.exe" 3
const {spawnSync} = require('node:child_process');
const path = require('node:path');
const steps = ['verified','isolated','enabled','styles','popup'];
const issues = new Set(['download','hash','extract','folder','runtime','isolation',
                        'extension','form','styles','popup','timeout','helper']);

function decode(status, raw) {
  const invalid = new Error('Invalid diagnostic report');
  let r;
  try { r = JSON.parse(raw); } catch { throw invalid; }
  if (!r || Object.keys(r).sort().join() !== 'checks,cleanup,issue,state' ||
      !Array.isArray(r.checks) || ![true,false,null].includes(r.cleanup)) throw invalid;
  const n = r.checks.length;
  if (n > steps.length || r.checks.some((s,i) => s !== steps[i] &&
      !(i === 3 && s === 'popup' && n === 4 && r.issue === 'styles'))) throw invalid;
  const complete = n === steps.length;
  if (status !== (complete ? 0 : 2) || (complete ? r.issue !== null : !issues.has(r.issue)) ||
      r.state !== (complete ? 'passed' : n >= 3 ? 'partial' : 'failed') ||
      (r.cleanup === null && r.issue !== 'folder')) throw invalid;
  return r;
}

function run(file, count = '1') {
  if (!file || !/^(?:[1-9]|10)$/.test(count)) {
    throw new Error('Usage: node tests/compatibility.cjs "path to Sub Search.exe" [1-10]');
  }
  const exe = path.resolve(file);
  const wine = process.platform === 'linux' && process.env.WINELOADER;
  for (let i = 1; i <= Number(count); i++) {
    const start = performance.now();
    const result = spawnSync(wine || exe, [...(wine ? [exe] : []), '--bitwarden-check'], {
      stdio:['ignore','pipe','ignore'], timeout:175000, maxBuffer:4096, windowsHide:true
    });
    if (result.error) throw new Error('Diagnostic failed to start or timed out');
    const report = decode(result.status,result.stdout);
    console.log(JSON.stringify({run:i,ms:Math.round(performance.now()-start),...report}));
    if (report.state !== 'passed' || !report.cleanup) process.exitCode = 2;
    if (!report.cleanup) break;
  }
}
if (require.main === module) {
  try { run(...process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
module.exports = {decode};
