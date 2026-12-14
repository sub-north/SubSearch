// CHROMIUM=/usr/bin/chromium node tests/translate.cjs
// Browser API doubles keep the test independent of runtime model downloads.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

async function run() {
  const script = fs.readFileSync(path.join(__dirname, '../assets/translate.js'), 'utf8');
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(3000);
    const errors = [];
    let html;
    const url = 'https://translation.glass.invalid/';
    page.on('pageerror', error => errors.push(error.message));
    page.on('console', msg => errors.push(msg.text()));
    await page.route('**/*', route => {
      if (route.request().url() !== url || !route.request().isNavigationRequest()) {
        errors.push('Unexpected network request');
        return route.abort();
      }
      return route.fulfill({ contentType: 'text/html', body: html });
    });
    const fixture = async (lang, body, availability = 'available') => {
      html = `<!doctype html><html lang="${lang}"><title>Fixture</title><body>${body}</body></html>`;
      await page.goto(url);
      await page.evaluate(status => {
        window.calls = { languages: [], input: [], samples: [], created: 0, closed: 0 };
        window.Translator = status === 'missing' ? undefined : class {
          static async availability(pair) {
            calls.languages.push([pair.sourceLanguage, pair.targetLanguage]);
            return status;
          }
          static async create() {
            calls.created++;
            if (status === 'downloadable' && !navigator.userActivation.isActive) throw Error();
            return new this();
          }
          async translate(value) {
            calls.input.push(value);
            if (value === 'Espera') await new Promise(done => window.resume = done);
            if (value === 'Error') throw Error('Model error');
            if (value === 'Literal') return '<em>$&</em>';
            return ({ Hola: 'Hello', mundo: 'world', Espera: 'Wait' })[value] || 'English';
          }
          destroy() { calls.closed++; }
        };
        window.LanguageDetector = class {
          static async availability() { return 'available'; }
          static async create() { return new this(); }
          async detect(value) {
            calls.samples.push(value);
            return [{ detectedLanguage: 'es', confidence: 0.99 }];
          }
          destroy() { calls.closed++; }
        };
      }, availability);
    };
    const translate = (manual = false) => page.evaluate(`${script}(${manual})`);
    const calls = () => page.evaluate(() => window.calls);
    const content = () => page.locator('main').textContent();
    const dialog = page.getByRole('dialog');
    const protectedText = `
      <form><p>private</p><input value="private"></form><textarea>private</textarea>
      <select><option>private</option></select><button>private</button>
      <div contenteditable><i>private</i></div><div role="textbox">private</div>
      <div data-sensitive>private</div><details><p>private</p></details>
      <div data-secret>private</div><div role="searchbox">private</div>
      <div style="content-visibility:hidden">private</div><div style="font-size:0">private</div>
      <div hidden>private</div><div aria-hidden="true"><p>private</p></div>
      <div style="display:none">private</div><div style="visibility:hidden">private</div>
      <div style="opacity:0"><div>private</div></div><div style="-webkit-text-security:disc">private</div>
      <code>private</code><pre>private</pre><div translate="no">private</div>
      <div class="notranslate">private</div><aside lang="en">private</aside>
      <script type="application/json">"private"</script><style>/* private */</style>`;
    await fixture('es-MX', `<main> Hola <em>mundo</em> Hola </main>${protectedText}`);
    const original = await page.locator('body').innerHTML();
    await page.evaluate(() => window.em = document.querySelector('em'));
    await translate();
    assert.equal(await content(), ' Hello world Hello ');
    assert(await page.evaluate(() => window.em === document.querySelector('em')));
    await translate();
    assert.deepEqual(await calls(), {
      languages: [['es', 'en']], input: ['Hola', 'mundo'], samples: [], created: 1, closed: 1
    });
    await translate(true);
    assert.equal(await page.locator('body').innerHTML(), original);
    await translate(true);
    await page.locator('em').evaluate(el => el.firstChild.data = 'updated');
    await translate(true);
    assert.equal(await content(), ' Hola updated Hola ');

    await fixture('en-GB', '<main>English</main>');
    await translate();
    assert.deepEqual((await calls()).languages, []);
    assert.equal(await dialog.count(), 0);
    await fixture('', '<main>Hola mundo. Este es un ejemplo en español con bastante contenido.</main>' + protectedText);
    await translate();
    assert.equal(await content(), 'English');
    assert.equal((await calls()).samples.length, 1);
    assert(!(await calls()).samples[0].includes('private'));
    assert.equal((await calls()).closed, 2);
    await fixture('', '<main>Hola</main>');
    await page.evaluate(() => window.LanguageDetector.prototype.detect =
      async () => [{ detectedLanguage: 'es', confidence: 0.12 }]);
    await translate();
    assert.equal(await content(), 'Hola');
    assert.equal((await calls()).created, 0);
    await fixture('', '<main>Hola</main>');
    await page.evaluate(() => {
      window.LanguageDetector = undefined;
      document.body.lang = 'es';
    });
    await translate();
    assert.equal(await content(), 'Hello');

    for (const status of ['missing', 'unavailable']) {
      await fixture('es', '<main>Hola</main>', status);
      await translate();
      assert.equal(await dialog.count(), 0);
      await translate(true);
      assert.match(await dialog.innerText(), /unavailable/i);
      assert.equal((await calls()).created, 0);
      assert.equal(await content(), 'Hola');
      await dialog.getByRole('button', { name: 'Close' }).click();
      assert.equal(await dialog.count(), 0);
    }
    await fixture('es', '<main>Hola</main>', 'downloadable');
    await translate();
    assert.equal(await dialog.count(), 0);
    await translate(true);
    assert.equal((await calls()).created, 0);
    await dialog.getByRole('button', { name: /download/i }).evaluate(button => button.click());
    assert.equal((await calls()).created, 0);
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'detached' });
    await translate(true);
    await dialog.getByRole('button', { name: /download/i }).click();
    await page.getByText('Hello', { exact: true }).waitFor();
    assert.equal(await dialog.count(), 0);
    assert.equal((await calls()).created, 1);

    await fixture('es', '<main>Hola <em>Espera</em></main>');
    const pending = translate();
    await page.waitForFunction(() => window.resume);
    await translate(true);
    await page.evaluate(() => window.resume());
    await pending;
    assert.equal(await content(), 'Hola Espera');
    assert.equal((await calls()).closed, 1);

    await fixture('es', '<main>Literal <span>Error</span></main>');
    await translate(true);
    assert.equal(await content(), '<em>$&</em> Error');
    assert.equal(await page.locator('main em').count(), 0);
    assert.match(await dialog.innerText(), /restore/i);
    await dialog.getByRole('button', { name: 'Close' }).click();
    await translate(true);
    assert.equal(await content(), 'Literal Error');

    await fixture('es', '<main>' + '<p>Hola</p>'.repeat(700) + '</main>');
    await translate();
    assert.deepEqual((await calls()).input, ['Hola']);
    assert.equal(await page.getByText('Hello', { exact: true }).count(), 600);
    await translate(true);
    assert.equal(await page.getByText('Hola', { exact: true }).count(), 700);
    assert.deepEqual(errors, []);
    console.log('Passed on-device API mocks, language detection, privacy, undo, cancellation, unavailable and download paths');
  } finally {
    await browser.close();
  }
}
run().catch(error => { console.error(error); process.exitCode = 1; });
