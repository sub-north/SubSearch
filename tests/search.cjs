// node tests/search.cjs          Offline Chromium comparison of navigation sequences.
// node tests/search.cjs --google One live, fresh-tab direct search. No retries.
// The input stands in for the native editor. Browser and page creation precede Enter.
const {chromium} = require('playwright');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const home = 'https://start.glass.invalid/';
const query = 'rust programming language';
const search = 'https://www.google.com/search?' + new URLSearchParams({q:query});
const asset = name => fs.readFileSync(path.join(__dirname, '../assets', name), 'utf8');
const blank = {contentType:'text/html', body:asset('index.html'), headers:{
  'Content-Security-Policy':asset('home.csp').trim(),
  'Cache-Control':'no-store', 'X-Content-Type-Options':'nosniff'
}};
const fixture = {contentType:'text/html', body:`<!doctype html><meta charset="utf-8">
  <link rel="icon" href="data:,"><title>Test results</title>
  <main id="search"><a href="https://example.invalid/"><h3>Rust Programming Language</h3></a></main>`};

// Install before parsing. Sample the frame after a non-obscured result heading
// reaches the viewport, allowing a paint between callbacks. This estimates paint.
function watchResults() {
  if (window !== top || location.origin !== 'https://www.google.com' ||
      location.pathname !== '/search') return;
  function frame() {
    for (const h of document.querySelectorAll('#search a[href] h3, #rso a[href] h3')) {
      if (!h.checkVisibility({opacityProperty:true, visibilityProperty:true}) || !h.innerText.trim()) continue;
      const {x,y,width,height} = h.getBoundingClientRect();
      if (width && height && h.contains(document.elementFromPoint(x+width/2, y+height/2))) {
        requestAnimationFrame(() => { window.glassResultTime = performance.timeOrigin + performance.now(); });
        return;
      }
    }
    requestAnimationFrame(frame);
  }
  requestAnimationFrame(frame);
}

async function submit(page, seedHome) {
  await page.evaluate(value => {
    const input = document.body.appendChild(document.createElement('input'));
    input.value = value;
    input.focus();
    input.onkeydown = event => {
      if (event.key === 'Enter' && event.isTrusted)
        window.glassEnter = performance.timeOrigin + event.timeStamp;
    };
  }, query);
  await page.keyboard.press('Enter');
  const start = await page.evaluate(() => window.glassEnter);
  assert(Number.isFinite(start), 'Enter did not reach the focused test input');
  if (seedHome) await page.goto(home, {waitUntil:'load'});
  const response = await page.goto(search, {waitUntil:'commit'});
  assert(response.ok(), 'Search returned HTTP ' + response.status());
  assert.equal(new URL(response.url()).pathname, '/search', 'Redirected away from search');
  const time = await page.waitForFunction(() => window.glassResultTime);
  const elapsed = await time.jsonValue() - start;
  assert(elapsed > 0);
  return Math.round(elapsed * 10) / 10;
}

async function trial(browser, seedHome, live) {
  const context = await browser.newContext({serviceWorkers:'block'});
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(15000);
    if (!live) await page.route('**/*', route => {
      const url = route.request().url();
      if (url === home) return route.fulfill(blank);
      if (url === search) return route.fulfill(fixture);
      return route.abort();
    });
    await page.addInitScript(watchResults);
    const fresh = await submit(page, seedHome);
    if (live) return {fresh};
    // A second search starts from Home with an existing controller in both versions.
    await page.goto(home);
    const repeat = await submit(page, false);
    const probe = asset('timing.js');
    assert.equal(await page.evaluate(probe), await page.evaluate(() => performance.timeOrigin));
    await page.locator('#search').evaluate(el => el.hidden = true);
    assert.equal(await page.evaluate(probe), null);
    return {fresh, repeat};
  } finally {
    await context.close();
  }
}

async function run() {
  const live = process.argv[2] === '--google';
  assert.equal(process.argv.length, live ? 3 : 2, 'Usage: node tests/search.cjs [--google]');
  const executablePath = process.env.CHROMIUM || (fs.existsSync('/usr/bin/chromium') ? '/usr/bin/chromium' : undefined);
  const browser = await chromium.launch({executablePath});
  try {
    console.log('Chromium', browser.version(), 'Enter to estimated visible result (ms)');
    if (live) {
      console.log('Google direct', await trial(browser, false, true));
      return;
    }
    const samples = {'0.6':[], '0.6.1':[]};
    for (let i=0; i<10; i++) {
      const order = Object.keys(samples);
      if (i%2) order.reverse();
      for (const version of order) samples[version].push(await trial(browser, version==='0.6', false));
    }
    for (const [version, runs] of Object.entries(samples)) {
      for (const phase of ['fresh', 'repeat']) {
        const values = runs.map(run=>run[phase]).sort((a,b)=>a-b);
        const mid = values.length / 2;
        console.log('Fixture', version, phase, 'median', ((values[mid-1]+values[mid])/2).toFixed(1),
          'samples', values.join(', '));
      }
    }
  } finally {
    await browser.close();
  }
}
run().catch(error => {
  console.error('No timing:', error.message.split('\n')[0]);
  process.exitCode = 1;
});
