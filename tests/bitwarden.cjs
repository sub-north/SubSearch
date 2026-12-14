// Offline control and real extension checks. Use only a fresh, signed-out profile.
const assert = require('node:assert/strict');
const {chromium} = require('playwright');
const {createHash} = require('node:crypto');
const {execFileSync} = require('node:child_process');
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
const url = 'https://form.subsearch.invalid/';
const read = f => fs.readFileSync(path.join(__dirname,'../assets/check',f),'utf8');
const sha = '18444dfc673d1869fbcde50faf3225536e669a37f58d0142d9c4204c19320425';
async function run() {
  const zip = path.resolve(process.argv[2] || 'oss-dist-chrome-2026.11.1.zip');
  assert.equal(createHash('sha256').update(fs.readFileSync(zip)).digest('hex'), sha, 'Unexpected Bitwarden release');
  const form = read('form.html'), control = read('control.js'), probe = read('form.js'), popup = read('popup.js');
  assert.doesNotMatch(form,/<script|<iframe|action\s*=|src\s*=/i);
  assert.doesNotMatch(control+probe+popup,/\.value|innerText|textContent|postMessage|localStorage|fetch\(/);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(),'subsearch-check-'));
  try {
    const ext = path.join(dir,'extension');
    fs.mkdirSync(ext);
    if(process.platform === 'win32') execFileSync('tar.exe',['-xf',zip,'-C',ext]);
    else execFileSync('unzip',['-q',zip,'-d',ext]);
    const manifest = JSON.parse(fs.readFileSync(path.join(ext,'manifest.json')));
    assert.equal(manifest.version,'2026.11.1');
    assert.equal(manifest.action.default_popup,'popup/index.html');
    for (const on of [false,true]) {
      const args = ['--disable-background-networking','--disable-sync','--host-resolver-rules=MAP * ~NOTFOUND'];
      if (on) args.push('--disable-extensions-except='+ext,'--load-extension='+ext);
      const context = await chromium.launchPersistentContext(path.join(dir,on?'extension-test':'control'),{
        executablePath:process.env.CHROMIUM,headless:!process.env.HEADED,ignoreDefaultArgs:['--disable-extensions'],args
      });
      try {
        await context.route(/^https?:/,r=>r.request().url()===url?
          r.fulfill({contentType:'text/html',body:form,headers:{'content-security-policy':"default-src 'none'; form-action 'none'; base-uri 'none'"}}):
          r.abort());
        const page = context.pages()[0];
        await page.goto(url);
        assert.equal(await page.locator('input:enabled').count(),0);
        assert.equal(await page.evaluate(control),!on);
        assert.equal(await page.evaluate(probe),on,'Extension CSS should appear only with the verified package');
        assert.equal(await page.evaluate(popup),false);
        if(!on) {console.log('Passed negative control');continue;}
        console.log('Passed real content stylesheet on the local dummy form');
        const worker = context.serviceWorkers()[0] || await context.waitForEvent('serviceworker',{timeout:9000});
        assert(worker.url().endsWith('/background.js'));
        const id = new URL(worker.url()).host;
        assert.match(id,/^[a-p]{32}$/);
        assert.equal(await worker.evaluate(()=>chrome.runtime.getManifest().version),manifest.version);
        console.log('Passed worker registration and version');
        const panel = await context.newPage();
        await panel.goto('chrome-extension://'+id+'/popup/index.html');
        await panel.locator('app-root :is(button,input,a[href])').first().waitFor({state:'attached',timeout:35000});
        assert.equal(await panel.evaluate(popup),true);
        console.log('Passed signed-out Bitwarden popup rendering in Chromium');
      } finally {await context.close();}
    }
  } finally {fs.rmSync(dir,{recursive:true,force:true,maxRetries:6,retryDelay:300});}
}
run().catch(err=>{console.error(err.message.slice(0,360)); process.exitCode=1});
