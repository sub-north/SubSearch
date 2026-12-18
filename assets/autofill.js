(function chooseSubVaultFields(origin, login) {
  'use strict';
  if (window.top !== window.self || location.origin !== origin || location.protocol !== 'https:'
      || document.visibilityState !== 'visible') return false;
  function okay(field) {
    return field instanceof HTMLInputElement && !field.disabled && !field.readOnly
      && field.getClientRects().length !== 0 && getComputedStyle(field).visibility === 'visible'
      && !field.closest('[inert]') && field.getAttribute('autocomplete') !== 'off';
  }
  const forms = Array.from(document.forms).map(form => {
    if (form.method !== 'post' || (form.target && form.target !== '_self')
        || form.getAttribute('autocomplete') === 'off') return null;
    let dest;
    try { dest = new URL(form.action,location.href); } catch {return null;}
    if(dest.origin !== origin || dest.username || dest.password) return null;
    if (Array.from(form.elements).some(x => x.hasAttribute('formaction') || x.hasAttribute('formtarget') || x.hasAttribute('formmethod'))) return null;
    const inputs = Array.from(form.elements).filter(okay);
    const secrets = inputs.filter(x => x.type === 'password');
    if (secrets.length !== 1 || secrets[0].value || secrets[0].autocomplete === 'new-password') return null;
    const explicitlyNamed = inputs.filter(x => x.autocomplete === 'username');
    const fallback = inputs.filter(x => x.type === 'text' || x.type === 'email');
    const names = explicitlyNamed.length ? explicitlyNamed : fallback;
    if(names.length!==1 || names[0].value || names[0]===secrets[0]) return null;
    return [names[0],secrets[0]];
  }).filter(Boolean);
  if (forms.length!==1) return false;
  if (login === null) return true;
  if (typeof login.username !== 'string' || typeof login.password !== 'string'
      || !login.username || !login.password || login.username.length > 512 || login.password.length > 2048) return false;
  if (location.origin !== origin || forms[0][0].value || forms[0][1].value) return false;
  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value')?.set;
  if (!set) return false;
  set.call(forms[0][0],login.username);
  set.call(forms[0][1],login.password);
  return true;
})
