// Run with Node and Playwright. The default runs against the exact bundled HTML.
// With --windows, launch the actual WebView2 host using disposable local data.
const {chromium} = require('playwright');
const {spawn} = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const assert = require('node:assert/strict');
const delay = ms=>new Promise(ok=>setTimeout(ok,ms));
async function run() {
  let browser, app, folder;
  const errors = [];
  const csp = fs.readFileSync(path.join(__dirname, '../assets/home.csp'), 'utf8').trim();
  const native = process.argv[2] === '--windows';
  try {
    let page;
    if (native) {
      assert.equal(process.platform,'win32');
      folder = fs.mkdtempSync(path.join(os.tmpdir(),'glass-test-'));
      const exe = path.resolve(process.argv[3] || 'Sub Search.exe');
      assert(fs.existsSync(exe), 'Expected a path to the built Windows executable');
      app = spawn(exe, ['--load-home'], {env:{
        ...process.env, LOCALAPPDATA:folder, WEBVIEW2_USER_DATA_FOLDER:folder,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port=0'
      }});
      const ports = [folder, path.join(folder, 'EBWebView')].map(dir=>path.join(dir, 'DevToolsActivePort'));
      let port, launchError;
      app.once('error', err=>{launchError=err;});
      for (let i=0; i<200 && !port; i++) {
        if (launchError) throw launchError;
        assert.equal(app.exitCode, null, 'Sub Search stopped before WebView2 started');
        const portFile = ports.find(file=>fs.existsSync(file));
        if (portFile) port = Number(fs.readFileSync(portFile,'utf8').split('\n')[0]);
        if (!port) await delay(100);
      }
      assert(port>0 && port<65536, 'Expected WebView2 to open the disposable test profile');
      browser = await chromium.connectOverCDP('http://127.0.0.1:'+port);
      for(let i=0;i<100 && !page;i++) {
        page = browser.contexts().flatMap(c=>c.pages()).find(p=>p.url()==='https://start.glass.invalid/');
        if (!page) await delay(100);
      }
      assert(page,'Expected the embedded Sub Search start page');
    } else {
      browser=await chromium.launch({executablePath:process.env.CHROMIUM || undefined});
      page=await browser.newPage({viewport:{width:1495,height:786}});
      page.on('pageerror', e=>errors.push(e.message));
      page.on('console', msg=>{ if(msg.type()==='error') errors.push(msg.text()); });
      await page.route('**/*',route=>{
        if (route.request().url() !== 'https://start.glass.invalid/') {
          errors.push('Unexpected external request');
          return route.abort();
        }
        return route.fulfill({path:path.join(__dirname,'../assets/index.html'),
          headers:{'Content-Security-Policy':csp,'X-Content-Type-Options':'nosniff','Cache-Control':'no-store'}});
      });
      await page.goto('https://start.glass.invalid/');
    }
    page.setDefaultTimeout(5000);
    const checkHome = async()=>{
      await page.waitForURL('https://start.glass.invalid/');
      assert.equal(await page.title(), 'Sub Search');
      if (native) await page.waitForFunction(()=>document.visibilityState==='hidden',null,{polling:100});
      assert.equal(await page.locator('body').innerText(), '');
      assert.equal(await page.locator('body > *,script,style,link[rel=stylesheet]').count(), 0);
      const surface = await page.evaluate(()=>[document.body,document.documentElement].map(el=>{
        const style = getComputedStyle(el);
        return [style.backgroundColor,style.backgroundImage];
      }));
      assert.deepEqual(surface, [['rgba(0, 0, 0, 0)','none'],['rgba(0, 0, 0, 0)','none']]);
    };
    await checkHome();
    if (!native) {
      await page.setViewportSize({width:480,height:320});
      await checkHome();
      await page.setViewportSize({width:1495,height:826});
    }
    const url='https://navigation.glass.invalid/';
    await page.route(url,route=>route.fulfill({
      contentType:'text/html',
      body:'<!doctype html><title>Local page</title><button onclick="this.textContent=1+1">Calculate</button>'
    }));
    await page.goto(url);
    if(native) await page.waitForFunction(()=>document.visibilityState==='visible',null,{polling:100});
    await page.getByRole('button',{name:'Calculate'}).click();
    await page.getByRole('button',{name:'2'}).waitFor();
    await page.goBack();
    await checkHome();
    await page.goForward();
    assert.equal(await page.title(), 'Local page');
    await page.reload();
    await page.getByRole('button',{name:'Calculate'}).waitFor();
    await page.goBack();
    await checkHome();
    assert.deepEqual(errors,[]);
    console.log('Passed blank transparent home, offline navigation, click, JavaScript, back, forward and reload in '+(native?'WebView2':'Chromium'));
  } finally {
    try {
      if(browser) await browser.close();
    } finally {
      if(app && app.exitCode===null) {app.kill(); await delay(1000);}
      if(folder) fs.rmSync(folder,{recursive:true,force:true,maxRetries:5,retryDelay:500});
    }
  }
}
run().catch(e=>{console.error(e);process.exitCode=1;});
