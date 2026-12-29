const https = require("https"), fs = require("fs");
const page = `<title>stand-in</title><style>*{font:22px sans-serif}a,button{position:fixed;left:20px;width:400px;height:50px;background:#c8e6ff}</style>
<a style="top:30px" target="_blank" href="https://github.com/a/plain?x=1&y=2">plain</a>
<button style="top:110px" onclick="window.open('https://github.com/a/script')">script</button>
<button style="top:190px" onclick="const w=window.open('about:blank');setTimeout(()=>w.location='https://github.com/a/late',500)">late</button>
<button style="top:270px" onclick="window.open('https://accounts.google.com/popup','_blank','width=400,height=300')">popup</button>`;
https.createServer({ pfx: fs.readFileSync("c.pfx"), passphrase: "x" }, (q, r) => {
  if (!/favicon/.test(q.url)) fs.appendFileSync("seen.txt", `   ${q.headers.host}${q.url} from ${q.headers["user-agent"].slice(-30)}\n`);
  r.setHeader("content-type", "text/html");
  r.end(q.headers.host === "claude.ai" ? page : `<title>${q.headers.host}${q.url}</title><h1>${q.headers.host}${q.url}`);
}).listen(443, "127.0.0.1");
