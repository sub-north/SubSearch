(() => {
  if (location.href !== 'https://form.subsearch.invalid/') return false;
  const marker = document.querySelector('#sub-synthetic > #marker');
  return !!marker && getComputedStyle(marker).display === 'inline'
    && document.querySelectorAll('input:disabled').length === 2;
})()
