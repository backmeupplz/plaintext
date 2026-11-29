// Open the check page on install (the service worker has no navigator.credentials).
chrome.runtime.onInstalled.addListener(() => chrome.tabs.create({ url: 'prf.html' }))
