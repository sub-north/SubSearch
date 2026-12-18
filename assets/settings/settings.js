'use strict';

const $ = selector => document.querySelector(selector);
const all = selector => Array.from(document.querySelectorAll(selector));
const port = window.chrome?.webview;
const post = (action, fields = {}) => port?.postMessage({action, ...fields});
const set = (key, value) => post('set', {key, value});
const sections = all('section');
const picker = $('header select');
const search = $('#find');
const alertBox = $('[role=alert]');
let state;
let section;

function element(tag, text, className) {
  const el = document.createElement(tag);
  if (text) el.textContent = text;
  if (className) el.className = className;
  return el;
}

function icon(name) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  const use = document.createElementNS(ns, 'use');
  use.setAttribute('href', '#i-' + name);
  svg.setAttribute('aria-hidden', 'true');
  svg.append(use);
  return svg;
}

function removeButton(name, remove) {
  const button = element('button', '', 'icon');
  button.append(icon('close'));
  button.title = 'Remove ' + name;
  button.setAttribute('aria-label', button.title);
  button.onclick = remove;
  return button;
}

function showError(message) {
  alertBox.hidden = !message;
  alertBox.querySelector('span').textContent = message || '';
  if (message) $('main').scrollTop = 0;
}
alertBox.querySelector('button').onclick = () => showError('');

// Index only the built-in labels. Browsing data is searched within its own list.
const modeHints = {
  clear:'Use clear glass on Home and keep navigation opaque.',
  frosted:'Blur the desktop behind Sub Search on supported versions of Windows 11.',
  solid:'Hide the desktop behind an opaque window. Sub Search keeps your opacity settings for later.'
};
const links = sections.map(page => {
  const name = page.querySelector('h1').textContent;
  const button = element('button', name);
  button.prepend(icon(page.id));
  button.dataset.page = page.id;
  const keywords = page.id === 'appearance' ? Object.values(modeHints).join(' ') : '';
  button.dataset.keywords = (page.textContent + ' ' + keywords).toLowerCase();
  if (page.id === 'bookmarks') $('nav').append(element('h2', 'Library'));
  $('nav').append(button);
  picker.add(new Option(name, page.id));
  return button;
});

function filterSections() {
  const terms = search.value.trim().toLowerCase().split(/\s+/);
  for (const [i, link] of links.entries()) {
    link.hidden = !terms.every(word => link.dataset.keywords.includes(word));
    picker.options[i].hidden = link.hidden;
  }
  $('nav h2').hidden = !!search.value;
  $('#noResults').hidden = links.some(link => !link.hidden);
}
function selectPage(id) {
  pageIndex = 0;
  if(!state) return;
  section = sections.find(page => page.id === id) || sections[0];
  for (const page of sections) page.hidden = page !== section;
  for (const link of links) {
    if (link.dataset.page === section.id) link.setAttribute('aria-current','page');
    else link.removeAttribute('aria-current');
  }
  search.value = '';
  filterSections();
  picker.value = section.id;
  document.title = section.querySelector('h1').textContent + ' · Sub Search';
  $('main').scrollTop = 0;
  if (section.id === 'webapps') prefillWebapp();
  renderList();
}

for (const button of all('[data-page]')) button.onclick = () => selectPage(button.dataset.page);
for (const button of all('[data-action]')) button.onclick = () => post(button.dataset.action);
picker.onchange = () => selectPage(picker.value);
search.oninput = filterSections;
search.onkeydown = e => {
  if (e.key === 'Enter') {
    const match = links.find(link => !link.hidden);
    if (match) selectPage(match.dataset.page);
  }
};
document.addEventListener('keydown', e => {
  if (e.ctrlKey && e.key.toLowerCase() === 'f' && !$('dialog[open]')) {
    e.preventDefault();
    (section?.querySelector('input[type=search]') || search).select();
  }
});

// Update the illustration while dragging. Commit only a completed change.
const swatches = all('[data-color]');
function preview() {
  const mode = $('input[name=mode]:checked')?.value || 'clear';
  const tint = $('#tint').value;
  const sample = $('#preview');
  sample.dataset.mode = mode;
  sample.style.setProperty('--tint', tint);
  for (const input of all('input[type=range]')) {
    input.nextElementSibling.textContent = input.value + '%';
    input.style.setProperty('--position', (input.value-input.min)*100/(input.max-input.min)+'%');
    sample.style.setProperty('--' + input.id, input.value + '%');
    input.disabled = input.id === 'image_opacity' ? !state?.settings.image : mode === 'solid';
  }
  for (const button of swatches) button.setAttribute('aria-pressed', button.dataset.color === tint);
  $('#modeHint').textContent = modeHints[mode];
}

for (const button of swatches) {
  button.style.backgroundColor = button.dataset.color;
  button.onclick = () => {
    $('#tint').value = button.dataset.color;
    preview();
    set('tint', button.dataset.color);
  };
}
for (const input of all('[data-setting], input[name=mode]')) {
  if (input.closest('#appearance')) input.oninput = preview;
  input.onchange = () => {
    let value = input.value;
    if (input.type === 'checkbox') value = input.checked;
    if (input.type === 'range' || input.id === 'sleep_minutes') value = Number(value);
    set(input.id || input.name, value);
  };
}
$('#removeImage').onclick = () => set('image', '');

function renderSettings(settings) {
  const sleep = $('#sleep_minutes');
  if (![...sleep.options].some(o => Number(o.value) === settings.sleep_minutes)) {
    sleep.add(new Option('After ' + settings.sleep_minutes + ' minutes', settings.sleep_minutes));
  }
  for (const input of all('[data-setting]')) {
    if (input.type === 'checkbox') input.checked = settings[input.id];
    else input.value = settings[input.id];
  }
  for (const radio of all('[name=mode]')) radio.checked = radio.value === settings.mode;
  $('#filename').textContent = settings.image.split(/[\\/]/).pop() || 'No image selected';
  $('#filename').title = settings.image;
  $('#removeImage').hidden = !settings.image;
  preview();
}

const restartUpdate = $('#restartUpdate');
restartUpdate.onclick = () => {
  restartUpdate.disabled = true;
  post('restartUpdate');
};

function renderUpdates(updates) {
  const phase = updates?.phase;
  const release = updates?.next ? 'version ' + updates.next : 'the update';
  const messages = {
    checking:['Checking for updates…','You can keep browsing.'],
    downloading:['Downloading ' + release + '…','You can keep browsing while Sub Search downloads and verifies the update.'],
    ready:[updates?.next ? 'Version ' + updates.next + ' is\u00a0ready' : 'Update ready',
      'Restarting closes all tabs. You could lose unsaved work.'],
    current:['Sub Search is up to date','Last checked at launch.'],
    unavailable:['Update status unavailable','Sub Search will try again the next time you launch it.'],
    rejected:['Couldn’t verify the update','Sub Search skipped this release. Your current version is unchanged.'],
    rollback:['Previous version restored','The update failed, so Sub Search reopened the previous version.'],
    updated:['Sub Search updated','The new version is now running.'],
    paused:['Updates paused','Sub Search can’t save updates in the app folder. Check the folder’s write permissions.']
  };
  const [title,detail] = Object.hasOwn(messages,phase) ? messages[phase] : messages.unavailable;
  $('#updateVersion').textContent = updates?.version || 'Unavailable';
  $('#updateTitle').textContent = title;
  $('#updateTitle').dataset.phase = phase || 'unavailable';
  $('#updateDetail').textContent = detail;
  const ready = phase === 'ready';
  restartUpdate.hidden = !ready;
  restartUpdate.disabled = !ready;
  $('nav [data-page=updates]').toggleAttribute('data-ready',ready);
}

const kind = $('#kind');
const kinds = new Map([...kind.options].map(o => [o.value, o.text]));
function permissionRow({origin, kind, state}) {
  const row = element('div', '', 'row');
  const name = kinds.get(kind);
  const site = element('div',origin);
  site.append(element('p', name));
  const choice = element('select');
  choice.setAttribute('aria-label', name + ' for ' + origin);
  choice.add(new Option('Ask', 'ask'));
  choice.add(new Option('Allow', 'allow'));
  choice.add(new Option('Block', 'deny'));
  choice.value = state;
  choice.onchange = () => post('permission', {origin, kind, state:choice.value});
  row.append(site, choice);
  return row;
}

function exceptionRow(host) {
  const row = element('div', '', 'row');
  row.append(element('span', host), removeButton(host, () => post('exception', {host, enabled:false})));
  return row;
}

let date;
function entryRow({url, title, time}, history) {
  const row = element('div', '', 'row entry');
  const open = element('button');
  const name = title || new URL(url).hostname;
  open.title = url;
  open.setAttribute('aria-label', 'Open ' + name);
  const text = element('div');
  text.append(element('span', name), element('p', url));
  open.append(icon(history ? 'history' : 'bookmarks'), text);
  if (history && time && time <= 8640000000000) {
    date ??= new Intl.DateTimeFormat(undefined,{dateStyle:'medium', timeStyle:'short'});
    open.append(element('time',date.format(time * 1000)));
  }
  open.onclick = () => post('open', {url});
  row.append(open, removeButton(name, () => post(history ? 'removeHistory' : 'removeBookmark', {url})));
  return row;
}

// The native host sends a full snapshot after every action. Bound DOM work to
// one page, search all records and keep the focused row on unrelated updates.
const pageSize = 40;
const pages = $('#pages');
const [previous, next] = pages.querySelectorAll('button');
const visibleRows = new WeakMap();
let pageIndex = 0;

function renderList() {
  if (!state || !section) return;
  const id = section.id;
  let list, items, createRow, empty;
  if (id === 'privacy') {
    list = $('#exceptions');
    items = state.exceptions;
    createRow = exceptionRow;
    empty = 'No site exceptions';
  } else if (id === 'permissions') {
    list = $('#rules');
    items = state.permissions;
    createRow = permissionRow;
    empty = 'No saved rules';
  } else if (id === 'history' || id === 'bookmarks') {
    const history = id === 'history';
    const filter = section.querySelector('input').value.trim().toLowerCase();
    list = section.querySelector('.entries');
    items = state[id];
    if (filter) items = items.filter(entry => (entry.title+' '+entry.url).toLowerCase().includes(filter));
    createRow = entry => entryRow(entry, history);
    empty = state[id].length ? 'No matches' : history ? 'No history yet' : 'No bookmarks yet';
    $('#clearHistory').disabled = !state.history.length;
  } else {
    pages.hidden = true;
    return;
  }

  pageIndex = Math.max(0, Math.min(pageIndex, Math.ceil(items.length/pageSize)-1));
  const first = pageIndex * pageSize;
  const visible = items.slice(first,first+pageSize);
  pages.hidden = items.length <= pageSize;
  if (!pages.hidden) {
    if (pages.nextElementSibling !== list) list.before(pages);
    previous.disabled = pageIndex === 0;
    next.disabled = first + pageSize >= items.length;
    pages.querySelector('span').textContent = (first+1)+'–'+(first+visible.length)+' of '+items.length;
  }
  const signature = JSON.stringify(visible.length ? visible : empty);
  if (!state.error && visibleRows.get(list) === signature) return;
  visibleRows.set(list, signature);
  const focused = list.contains(document.activeElement)
    ? [...list.querySelectorAll('button,select')].indexOf(document.activeElement) : -1;
  list.replaceChildren(...(visible.length ? visible.map(createRow) : [element('p',empty,'empty')]));
  if (focused >= 0) {
    const controls = list.querySelectorAll('button,select');
    (controls[focused] || controls[controls.length-1] || section.querySelector('input'))?.focus();
  }
}
for (const [button, delta] of [[previous,-1],[next,1]]) {
  button.onclick = () => {
    pageIndex += delta;
    renderList();
    if (button.disabled) (button === previous ? next : previous).focus({preventScroll:true});
    if (section.id === 'bookmarks' || section.id === 'history') $('main').scrollTop = 0;
    else pages.nextElementSibling.scrollIntoView({block:'start'});
  };
}
for (const input of all('section input[type=search]')) {
  input.oninput = () => {
    pageIndex = 0;
    renderList();
  };
}

function invalid(input, message) {
  input.setCustomValidity(message);
  input.reportValidity();
}
for (const form of all('form')) form.oninput = e => e.target.setCustomValidity('');

$('#exception').onsubmit = e => {
  e.preventDefault();
  const input = $('#exception input');
  const raw = input.value.trim();
  let url;
  try { url = new URL('https://' + raw); } catch {}
  if (!url || /[\s/?#@\\]/.test(raw) || (raw.includes(':') && !/^\[.*\]$/.test(raw))) {
    return invalid(input, 'Enter just a hostname, such as example.com.');
  }
  post('exception', {host:url.hostname, enabled:true});
  input.value = '';
};

function address(input, originOnly) {
  let url;
  try { url = new URL(input.value); } catch {}
  if (!url || !['https:', 'http:'].includes(url.protocol) || url.username || url.password ||
      /\.glass\.invalid\.*$/.test(url.hostname) || url.href.length > 4096) {
    return invalid(input, 'Enter a valid HTTP or HTTPS address.');
  }
  if (originOnly && url.href !== url.origin + '/') {
    return invalid(input, 'Enter only the site origin, such as https://example.com.');
  }
  return url;
}
$('#rule').onsubmit = e => {
  e.preventDefault();
  const input = $('#rule input');
  const url = address(input, true);
  if (!url) return;
  post('permission', {origin:url.origin, kind:kind.value, state:$('#decision').value});
  input.value = '';
};

for (const dialog of all('dialog')) dialog.querySelector('[type=button]').onclick = () => dialog.close();
const bookmarkDialog = $('#bookmarkDialog');
const fields = bookmarkDialog.querySelector('form').elements;
$('#addBookmark').onclick = () => {
  fields.title.value = state?.current?.title || '';
  fields.url.value = state?.current?.url || '';
  fields.url.setCustomValidity('');
  bookmarkDialog.showModal();
  (fields.url.value ? fields.title : fields.url).select();
};
bookmarkDialog.onsubmit = e => {
  e.preventDefault();
  const url = address(fields.url);
  if (!url) return;
  post('bookmark', {url:url.href, title:fields.title.value.trim()});
  $('#bookmarks input').value = '';
  pageIndex = 0;
  bookmarkDialog.close();
};
$('#clearHistory').onclick = () => $('#clearDialog').showModal();
$('#clearDialog').onsubmit = e => {
  e.preventDefault();
  post('clearHistory');
  $('#history input').value = '';
  $('#clearDialog').close();
};

const vaultIssues = {
  download: 'Could not download the package. Check your connection or use the verified offline ZIP.',
  hash: 'The package failed its integrity check. Nothing was installed.',
  extract: 'Windows could not extract the verified ZIP. Check available space and Windows tar.exe.',
  folder: 'Windows could not create an isolated test folder.',
  runtime: 'Install or update the Microsoft Edge WebView2 Evergreen Runtime and retry.',
  isolation: 'Could not confirm a separate WebView2 profile. The extension was not installed.',
  extension: 'WebView2 did not enable the extension. This runtime or its policies may restrict extensions.',
  form: 'The local control form did not load correctly.',
  styles: 'The extension stylesheet was not detected on the test form.',
  popup: 'The Bitwarden popup did not finish rendering.',
  timeout: 'The compatibility check timed out.',
  helper: 'The check could not start or return a result.'
};
function renderVault(vault) {
  const state = vault?.state || 'idle';
  const busy = state === 'running';
  const done = ['passed','partial','failed'].includes(state);
  const run = $('#vaultRun');
  run.disabled = busy;
  run.textContent = busy ? 'Checking…' : done ? 'Run again' : 'Run check';
  $('#vaultHeadline').textContent = ({idle:'Test the extension',running:'Checking Bitwarden',passed:'Extension checks passed',
    partial:'Some checks failed',failed:'Check stopped'})[state] || 'Check stopped';
  const status = $('#vaultStatus');
  if (!status.dataset.initial) status.dataset.initial = status.textContent;
  status.textContent = busy ? 'Checking the package and a disposable WebView2 profile. You can keep browsing.' :
    !done ? status.dataset.initial : state === 'passed' ? 'The extension loaded its styles and opened the signed-out popup.' :
    vaultIssues[vault.issue] || vaultIssues.helper;
  if (done && vault.cleanup === false) status.textContent += ' Windows may still be holding temporary test files.';
  const steps = $('#vaultSteps');
  steps.hidden = !done;
  for (const step of steps.children) {
    const ok = vault?.checks?.includes(step.dataset.check);
    step.classList.toggle('passed',!!ok);
    step.setAttribute('aria-label',step.textContent + (ok ? ' passed' : ' unverified'));
  }
}

const webappForm = $('#webappForm');
const webappList = $('#webappList');
let pendingWebapp = null;

// Arriving from the browser menu carries the current page in state.current.
function prefillWebapp() {
  if (!state) return;
  const {url = '', title = ''} = state.current || {};
  let page = null;
  try { page = new URL(url); } catch {}
  const usable = page && ['http:', 'https:'].includes(page.protocol) &&
    !/\.glass\.invalid\.*$/i.test(page.hostname) && !page.username && !page.password &&
    page.href.length <= 4096;
  const name = usable ? title.replace(/\s+/g, ' ').trim().slice(0, 64) : '';
  $('#webappName').value = name;
  $('#webappIcon').value = '';
  $('#webappUrl').value = usable ? page.href : '';
  clearWebappValidity();
  pendingWebapp = null;
}
function clearWebappValidity() {
  for (const input of [$('#webappName'), $('#webappIcon'), $('#webappUrl')]) input.setCustomValidity('');
}

function webappRow(app) {
  const row = element('div', '', 'row');
  const glyph = element('span', app.icon || '●');
  glyph.setAttribute('aria-hidden', 'true');
  const text = element('div');
  text.append(element('strong', app.name), element('p', app.url));
  const actions = element('div', '', 'actions');
  const open = element('button', 'Launch');
  open.title = 'Open in its own app window';
  open.setAttribute('aria-label', 'Launch ' + app.name);
  open.onclick = () => post('webappOpen', {id: app.id});
  actions.append(open, removeButton(app.name, () => post('webappRemove', {id: app.id})));
  row.append(glyph, text, actions);
  return row;
}

function renderWebapps(apps) {
  const list = Array.isArray(apps) ? apps : [];
  webappList.replaceChildren(...(list.length ? list.map(webappRow) : [element('p', 'No web apps yet', 'empty')]));
  if (pendingWebapp && list.some(app => app.name === pendingWebapp.name && app.url === pendingWebapp.url)) {
    // Clear the form only when a new entry appeared and nothing was retyped.
    if ($('#webappName').value === pendingWebapp.nameRaw && $('#webappUrl').value === pendingWebapp.urlRaw) {
      $('#webappName').value = '';
      $('#webappIcon').value = '';
      $('#webappUrl').value = '';
    }
    pendingWebapp = null;
  }
}

webappForm.onsubmit = e => {
  e.preventDefault();
  const nameInput = $('#webappName');
  const iconInput = $('#webappIcon');
  const urlInput = $('#webappUrl');
  const rawName = nameInput.value;
  const name = rawName.trim();
  if (!name || name.length > 64 || /[\u0000-\u001f<>:"/\\|?*]/.test(name) || name.endsWith('.')) {
    return invalid(nameInput, 'Enter a name of 1–64 characters without \\ / : * ? " < > | or a trailing dot.');
  }
  const url = address(urlInput, false);
  if (!url) return;
  const icon = iconInput.value.trim();
  if ([...icon].length > 8) return invalid(iconInput, 'Use a short icon of 1–8 characters.');
  pendingWebapp = {name, url: url.href, nameRaw: rawName, urlRaw: urlInput.value};
  post('webappCreate', {name, icon, url: url.href});
};

if (port) {
  port.addEventListener('message', ({data}) => {
    if (data?.type !== 'state') return;
    state = data;
    if (state.error) pendingWebapp = null;
    $('#loading').hidden = true;
    if (state.section === 'permissions') {
      const target = $('#rule input');
      try { target.value = new URL(state.current.url).origin; } catch { target.value = ''; }
      target.setCustomValidity('');
    }
    renderVault(state.vault);
    const openSubvault = $('[data-action=subvaultOpen]');
    openSubvault.disabled = Boolean(state.subvaultError);
    openSubvault.textContent = state.subvaultError || 'Open Sub Vault';
    renderUpdates(state.updates);
    renderSettings(state.settings);
    renderWebapps(state.webapps);
    if (!section || state.section) selectPage(state.section || location.hash.slice(1));
    else renderList();
    showError(state.error);
  });
  post('ready');
} else {
  $('#loading').hidden = true;
  showError('Open Settings inside Sub Search to load and save your preferences.');
}
