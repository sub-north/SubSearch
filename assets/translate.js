(async (manual) => {
  'use strict';
  if (window !== window.top || !document.body || !/^https?:$/.test(location.protocol) ||
      location.hostname === 'start.glass.invalid') return;

  // The host injects this expression once per navigation or menu command.
  // Keep a single, cancellable pass in this document. Never send text to the host.
  const key = Symbol.for('SubSearch.translateToEnglish');
  if (document[key]) {
    if (manual) await document[key]();
    return;
  }
  const changes = [];
  const controller = new AbortController();
  const { signal } = controller;
  const pause = () => globalThis.scheduler?.yield?.() ?? new Promise(done => setTimeout(done, 0));
  let panel;
  function release() {
    if (!panel && !changes.length && document[key] === undo) delete document[key];
  }
  function dismiss() {
    panel?.remove();
    panel = undefined;
    release();
  }
  async function undo() {
    if (signal.aborted) return;
    controller.abort();
    dismiss();
    // Sites may have replaced the node or edited it since translation.
    while (changes.length) {
      const [ref, before, after] = changes.pop();
      const node = ref.deref();
      const el = node?.parentElement;
      if (el && document.body?.contains(el) && !el.isContentEditable && !el.closest(excluded) &&
          node.data === after) node.data = before;
      if (changes.length && changes.length % 100 === 0) await pause();
    }
    release();
  }
  document[key] = undo;

  // Only an actual click inside the web view can authorise a model download.
  // No page strings, links, or remote services are used in this dialog.
  function explain(message, setup) {
    if (!manual || signal.aborted) return;
    panel = document.createElement('dialog');
    panel.lang = 'en';
    panel.dir = 'ltr';
    panel.setAttribute('aria-label', 'Translate to English');
    Object.assign(panel.style, {
      font: '16px/1.5 system-ui', maxWidth: 'min(24em, 80vw)', padding: '1.3em',
      color: '#f1f6ff', background: '#152538', border: '1px solid #52677d', borderRadius: '0'
    });
    const title = document.createElement('strong');
    title.textContent = 'Translate to English';
    const details = document.createElement('p');
    details.textContent = message;
    panel.append(title, details);
    function button(label, action) {
      const item = document.createElement('button');
      item.type = 'button';
      item.textContent = label;
      Object.assign(item.style, { font: 'inherit', padding: '.3em .7em', marginRight: '.5em' });
      item.onclick = event => { if (event.isTrusted) action(); };
      panel.append(item);
    }
    button('Close', dismiss);
    if (setup) {
      button('Download and translate', () => {
        panel.remove();
        panel = undefined;
        run(setup);
      });
    }
    panel.oncancel = dismiss;
    document.body.append(panel);
    panel.showModal();
  }
  async function run(action) {
    try {
      await action();
    } catch {
      explain(changes.length
        ? 'Translation stopped early. Use the translation command again to restore the original text.'
        : 'On-device translation could not start. Check the WebView2 Runtime and language pack, then try again.');
    } finally {
      release();
    }
  }
  async function withModel(api, options, name, use) {
    const status = await api.availability(options);
    if (signal.aborted) return;
    const start = async () => {
      const model = await api.create({ ...options, signal });
      try {
        if (!signal.aborted) await use(model);
      } finally {
        model.destroy();
      }
    };
    if (status === 'available') return start();
    if (status === 'downloadable' || status === 'downloading') {
      explain('WebView2 needs a model for ' + name + '. Downloading it uses your internet connection. Page text is processed on this device.', start);
    } else {
      explain('On-device ' + name + ' is unavailable for this page. Try the site’s English version or an offline translation app.');
    }
  }

  const excluded = [
    'script,style,noscript,template,canvas,svg,math,iframe,object,embed,code,pre,kbd,samp',
    'form,fieldset,label,button,input,select,option,textarea,output,datalist,[contenteditable]',
    '[hidden],[inert],[aria-hidden="true" i],details:not([open]),[translate="no" i],.notranslate',
    '[role="form" i],[role="textbox" i],[role="combobox" i],[role="searchbox" i],[role="spinbutton" i]',
    '[autocomplete],[data-private],[data-sensitive],[data-secret],[data-password]'
  ].join(',');
  function language(raw) {
    try { return new Intl.Locale(raw).language; } catch { return undefined; }
  }
  function eligible(node, source) {
    const el = node.parentElement;
    if (!el || !document.body?.contains(el) || el.isContentEditable || el.closest(excluded)) return false;
    const tag = el.closest('[lang]');
    if (tag && tag !== document.documentElement && tag.lang && language(tag.lang) !== source) return false;
    if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
    const style = getComputedStyle(el);
    return style.contentVisibility !== 'hidden' && style.webkitTextSecurity === 'none' &&
      style.color !== 'rgba(0, 0, 0, 0)' && style.fontSize !== '0px';
  }

  // Bound both the amount of work and the number of nodes retained for undo.
  // Yield even when a very large document consists solely of excluded content.
  async function collect(source) {
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const nodes = [];
    let budget = source ? 80000 : 1200;
    let deadline = performance.now() + 6;
    for (let seen = 0; seen < 12000 && nodes.length < 600 && budget > 0; seen++) {
      if (performance.now() >= deadline) {
        await pause();
        deadline = performance.now() + 6;
      }
      if (signal.aborted) break;
      const node = walker.nextNode();
      if (!node) break;
      if (!eligible(node, source) || node.length > 4096 || !/\p{L}/u.test(node.data)) continue;
      if (source && node.length > budget) break;
      nodes.push(node);
      budget -= node.length;
    }
    return nodes;
  }
  async function translate(source) {
    if (!source || source === 'und') {
      explain('The page language is unclear. Try the site’s English version or an offline translation app.');
      return;
    }
    if (source === 'en') {
      explain('This page is already marked or detected as English.');
      return;
    }
    const pair = { sourceLanguage: source, targetLanguage: 'en' };
    await withModel(globalThis.Translator, pair, 'translation to English', async translator => {
      const cache = new Map();
      const nodes = await collect(source);
      let deadline = performance.now() + 6;
      for (const node of nodes) {
        if (performance.now() >= deadline) {
          await pause();
          deadline = performance.now() + 6;
        }
        if (signal.aborted) return;
        if (!eligible(node, source) || node.length > 4096) continue;
        const before = node.data;
        const text = before.trim();
        if (!text) continue;
        if (!cache.has(text)) cache.set(text, await translator.translate(text, { signal }));
        if (signal.aborted) return;
        const result = cache.get(text);
        if (!result || result === text || !eligible(node, source) || node.data !== before) continue;
        const after = before.replace(text, () => result);
        node.data = after;
        changes.push([new WeakRef(node), before, after]);
      }
      if (!changes.length) explain('No visible text could be translated on this page.');
    });
  }
  async function onlineFallback() {
    if (!manual) return;
    const nodes = await collect();
    if (signal.aborted || !nodes.length) {
      explain('No visible text could be translated on this page.');
      return;
    }
    const cache = new Map();
    let translatedCount = 0;
    for (const node of nodes.slice(0, 80)) {
      if (signal.aborted) return;
      const before = node.data;
      const text = before.trim();
      if (text.length < 3 || text.length > 480 || !/\p{L}/u.test(text) || /^https?:\/\//i.test(text)) continue;
      if (!cache.has(text)) {
        try {
          const url = 'https://api.mymemory.translated.net/get?langpair=autodetect|en&q=' + encodeURIComponent(text);
          const res = await fetch(url, { signal });
          if (!res.ok) continue;
          const data = await res.json();
          const detected = String(data?.responseData?.detectedLanguage || '').toLowerCase();
          const out = String(data?.responseData?.translatedText || '').trim();
          const ok = data?.responseStatus === 200;
          if (!ok || !out || detected === 'en' || detected.startsWith('en-') ||
              /PLEASE SELECT TWO DISTINCT LANGUAGES|MYMEMORY WARNING|QUERY LENGTH LIMIT/i.test(out)) {
            cache.set(text, text);
          } else {
            cache.set(text, out);
          }
        } catch {
          if (!translatedCount) {
            explain('This page blocks in-page translation requests (site CSP).');
          }
          return;
        }
      }
      const result = cache.get(text);
      if (!result || result === text || node.data !== before) continue;
      const after = before.replace(text, () => result);
      node.data = after;
      changes.push([new WeakRef(node), before, after]);
      translatedCount++;
    }
    if (!translatedCount) explain('No non-English text needed translating on this page.');
  }
  await run(async () => {
    if (!globalThis.isSecureContext || typeof globalThis.Translator?.availability !== 'function' ||
        typeof globalThis.Translator?.create !== 'function' || !document.body.checkVisibility) {
      return onlineFallback();
    }
    const declared = language(document.body.lang) || language(document.documentElement.lang);
    const detector = globalThis.LanguageDetector;
    if (declared && declared !== 'und' && (declared !== 'en' || !manual || !detector?.availability || !detector?.create)) {
      return translate(declared);
    }
    if (!detector?.availability || !detector?.create) return onlineFallback();
    const status = await detector.availability({});
    if (status === 'unavailable') return onlineFallback();
    await withModel(detector, {}, 'language detection', async model => {
      const nodes = await collect();
      if (signal.aborted) return;
      const sample = nodes.filter(node => eligible(node)).map(node => node.data).join(' ').slice(0, 1200);
      if (!sample) return onlineFallback();
      const [best] = await model.detect(sample, { signal });
      if (!signal.aborted) await translate(best?.confidence >= 0.6 ? language(best.detectedLanguage) : declared);
    });
  });
})
