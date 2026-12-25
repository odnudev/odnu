// The app opens even when the computer can't be reached, to say so. Only the page's own
// files are kept, and the computer's are used whenever it answers. What it shows of your
// terminals is never kept here.
const SHELL = "odnu-shell";
const FILES = [
  "/",
  "/app.css",
  "/app.mjs",
  "/lines.mjs",
  "/sans.woff2",
  "/symbols.woff2",
  "/icon-192.png",
  "/manifest.webmanifest",
];

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(SHELL).then((c) => c.addAll(FILES)));
  self.skipWaiting();
});

self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== location.origin || !FILES.includes(url.pathname)) return;
  e.respondWith(fresh(e.request, url.pathname));
});

// When the computer last didn't answer: the page's other files don't each wait for it.
let lost = 0;

async function fresh(request, path) {
  const kept = await caches.open(SHELL);
  const had = await kept.match(path);
  if (had && Date.now() - lost < 10_000) return had;
  const r = await fetch(request, { signal: AbortSignal.timeout(had ? 4000 : 30_000) }).catch(() => null);
  if (r?.ok) {
    await kept.put(path, r.clone());
    return r;
  }
  // Nor is it Odnu's page when Tailscale answers that Odnu isn't running there.
  lost = Date.now();
  return had ?? r ?? Response.error();
}
