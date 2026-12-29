// A plain press on a link: handed over before the browser makes a window for it.
addEventListener("click", (e) => {
  if (e.defaultPrevented || e.button || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return;
  const link = e.composedPath().find((n) => n instanceof HTMLAnchorElement && n.href);
  if (!link || link.hasAttribute("download") || !leaves(link.href)) return;
  e.preventDefault();
  chrome.runtime.sendMessage({ url: link.href });
});
