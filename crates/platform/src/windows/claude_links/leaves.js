// Whether a link belongs in SH's Brave tab: any web page but Claude's own, which need this
// window's account, and those that sign in or connect something to it, which come back to it.
const OWN = ["claude.ai", "claudeusercontent.com", "platform.claude.com", "console.anthropic.com"];
const SIGN_IN = ["accounts.google.com", "appleid.apple.com", "login.microsoftonline.com", "login.live.com"];
const SIGN_IN_PATH = /(^|[\/_.-])(oauth2?|authorize|saml2?|sso|login|signin|installations)([\/_.-]|$)|^\/apps\/claude/i;

function leaves(address) {
  let url;
  try {
    url = new URL(address);
  } catch {
    return false;
  }
  const at = (names) => names.some((n) => url.hostname === n || url.hostname.endsWith("." + n));
  return (
    /^https?:$/.test(url.protocol) &&
    !at(OWN) &&
    !at(SIGN_IN) &&
    !["client_id", "redirect_uri", "SAMLRequest"].some((k) => url.searchParams.has(k)) &&
    !SIGN_IN_PATH.test(url.pathname)
  );
}
