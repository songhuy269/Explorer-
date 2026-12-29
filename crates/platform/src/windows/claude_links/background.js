importScripts("leaves.js");

// New tabs whose first page isn't known yet (opened empty, or by way of a page of Claude's).
const waiting = new Set();
// Links SH didn't take: they open here, once each.
const kept = new Set();

async function hand(url) {
  try {
    const answer = await chrome.runtime.sendNativeMessage("sh.claude.links", { url });
    if (answer && answer.ok) return;
  } catch (e) {
    console.warn("SH didn't take the link", e);
  }
  kept.add(url);
  chrome.tabs.create({ url });
}

chrome.runtime.onMessage.addListener((message) => {
  if (leaves(message.url)) hand(message.url);
});

async function take(tabId, url) {
  waiting.delete(tabId);
  if (kept.delete(url)) return;
  // Pop-ups stay: they are how a page signs in, and tell it the result.
  const tab = await chrome.tabs.get(tabId);
  if ((await chrome.windows.get(tab.windowId)).type !== "normal") return;
  await chrome.tabs.remove(tabId);
  hand(url);
}

chrome.webNavigation.onCreatedNavigationTarget.addListener(({ tabId, url }) => {
  if (leaves(url)) take(tabId, url);
  else waiting.add(tabId);
});
chrome.webNavigation.onBeforeNavigate.addListener(({ tabId, frameId, url }) => {
  if (frameId === 0 && waiting.has(tabId) && leaves(url)) take(tabId, url);
});
chrome.webNavigation.onCommitted.addListener(({ tabId, frameId, url }) => {
  if (frameId !== 0 || !waiting.has(tabId) || url === "about:blank") return;
  if (leaves(url)) take(tabId, url);
  else waiting.delete(tabId);
});
chrome.tabs.onRemoved.addListener((tabId) => waiting.delete(tabId));
