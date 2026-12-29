// Runs in every frame, and does nothing but ask the background for content.js where the frame is of the page's own origin,
// with nothing but such frames around it: a login form there is the page's own (DESIGN "Signing in by itself"). Every other
// frame (an ad's, another site's) gets no more than this.
;(() => {
  // A sandboxed frame's origin is opaque whatever its address says, as in content.js.
  if (window.top === window || window.origin !== location.origin || !/^https?:$/.test(location.protocol)) return
  try {
    for (let w = window; w !== window.top; w = w.parent) if (w.parent.location.origin !== location.origin) return
  } catch {
    return // another origin's, which can't be read
  }
  chrome.runtime.sendMessage({ action: 'ownFrame' }).catch(() => {})
})()
