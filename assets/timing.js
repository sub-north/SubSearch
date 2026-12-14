(() => {
  if (location.origin !== 'https://www.google.com' || location.pathname !== '/search' ||
      document.visibilityState !== 'visible') return null;
  for (const h of document.querySelectorAll('#search a[href] h3, #rso a[href] h3')) {
    const r = h.getBoundingClientRect();
    if (r.width && r.height && h.checkVisibility({opacityProperty:true, visibilityProperty:true}) &&
        h.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2))) {
      return performance.timeOrigin;
    }
  }
  return null;
})()
