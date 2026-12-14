// Exercise the bundled settings page using only synthetic native snapshots.
const {chromium} = require('playwright');
const path = require('node:path');
const assert = require('node:assert/strict');
const root = path.resolve(__dirname, '../assets/settings');
const url = 'https://settings.glass.invalid/';
const csp = "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' data:; connect-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
const version = '0.9.0-preview.1';
const next = '0.9.0-preview.2';
const settings = {mode:'clear', toolbar_opacity:75, home_opacity:49, tint:'#0b2238',
  image:'', image_opacity:65, ads:true, trackers:false, record_history:true, translate:false,
  sleep_minutes:5, search:'bing', home_search:'google', auto_group:false};

async function run() {
  const errors = [];
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM || undefined});
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(2500);
    await page.clock.install();
    page.on('pageerror', e => errors.push(e.message));
    page.on('console', m => { if (m.type()==='error') errors.push(m.text()); });
    await page.route('**/*', route => {
      const resource = route.request().url();
      const name = resource === url ? 'index.html' : resource.slice(url.length);
      if (!resource.startsWith(url) || !['index.html','settings.js','settings.css'].includes(name)) {
        errors.push('Unexpected request '+resource);
        return route.abort();
      }
      return route.fulfill({path:path.join(root,name),
        headers:{'Content-Security-Policy':csp, 'X-Content-Type-Options':'nosniff'}});
    });
    await page.addInitScript(() => {
      const port = new EventTarget();
      window.outbox = [];
      port.postMessage = value => window.outbox.push(value);
      window.chrome.webview = port;
    });
    const send = (updates,section) => page.evaluate(data => window.chrome.webview.dispatchEvent(
      new MessageEvent('message',{data})), {type:'state',settings,section,updates});
    const messages = () => page.evaluate(() => window.outbox.splice(0));
    const panel = page.locator('#updates');
    const status = panel.getByRole('status');
    const restart = panel.getByRole('button',{name:'Restart to update',exact:true});
    const link = page.getByRole('button',{name:'Updates',exact:true});
    await page.goto(url);
    assert.deepEqual(await messages(),[{action:'ready'}]);
    await send(undefined,'general');
    await link.click();
    assert.equal(await page.title(),'Updates · Sub Search');
    assert.equal(await panel.getByRole('button').count(),0);
    assert.match(await panel.innerText(),/GitHub.*only at launch/i);
    assert.match(await panel.innerText(),/signed/i);
    assert.match(await panel.innerText(),/setup.*Home.*bookmarks/i);

    for (const [phase,label] of [
      ['checking',/checking/i], ['downloading',/downloading/i], ['current',/up to date/i],
      ['unavailable',/unavailable/i], ['rejected',/couldn’t verify/i],
      ['rollback',/previous version/i], ['updated',/updated/i], ['paused',/paused/i]
    ]) {
      await send({version,phase,next:phase==='downloading'?next:null});
      assert((await panel.innerText()).includes(version),phase);
      assert.match(await status.innerText(),label);
      assert.equal((await panel.innerText()).includes(next),phase==='downloading');
      assert.equal(await panel.getByRole('button').count(),0,phase);
      if (phase==='current') {
        // Leaving Settings open must not schedule follow-up checks.
        await page.clock.fastForward(24*60*60*1000);
        assert.deepEqual(await messages(),[]);
      }
    }

    const ready = {version,phase:'ready',next};
    await send(ready,'general');
    await page.getByLabel('Find a setting').fill('updates');
    await page.keyboard.press('Enter');
    assert.equal(await link.getAttribute('aria-current'),'page');
    assert.equal(await link.getAttribute('data-ready'),'');
    assert.match(await status.innerText(),/ready/i);
    assert((await panel.innerText()).includes(next));
    assert.match(await panel.innerText(),/closes.*tabs.*unsaved work/i);
    assert.equal(await panel.getByRole('button').count(),1);
    assert(await restart.isEnabled());
    if (process.env.SUB_UPDATES_SCREENSHOT) await page.screenshot({path:process.env.SUB_UPDATES_SCREENSHOT});
    for (const width of [480,320]) {
      await page.setViewportSize({width,height:450});
      await page.getByLabel('Section').selectOption('general');
      await page.getByLabel('Section').selectOption('updates');
      assert(await page.evaluate(()=>[document.documentElement,document.querySelector('main')]
        .every(e=>e.scrollWidth<=e.clientWidth)), 'Updates overflows at '+width);
    }
    assert.deepEqual(await messages(),[]);
    await restart.press('Enter');
    assert.deepEqual(await messages(),[{action:'restartUpdate'}]);
    assert(await restart.isDisabled());
    await page.setViewportSize({width:1280,height:720});
    await send({version:next,phase:'updated',next:null});
    assert.equal(await link.getAttribute('data-ready'),null);
    assert.equal(await restart.count(),0);
    assert(!(await panel.innerText()).includes(version));
    assert((await panel.innerText()).includes(next));
    assert.deepEqual(await messages(),[]);
    assert.deepEqual(errors,[]);
    console.log('Passed update statuses, restart action, navigation, narrow layouts and CSP in Chromium.');
  } finally {
    await browser.close();
  }
}
run().catch(e=>{console.error(e);process.exitCode=1;});
