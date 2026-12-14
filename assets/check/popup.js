(() => {
  if (location.protocol !== 'chrome-extension:' || location.pathname !== '/popup/index.html') return false;
  const root = document.querySelector('app-root');
  return !!root && !root.querySelector('#loading') && !!root.querySelector('button, input, a[href]');
})()
