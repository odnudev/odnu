// The app opens even when the computer can't be reached, to say so. Only the page's own
// files are kept, and the computer's are used whenever it answers. What it shows of your
// terminals is never kept here. It also shows what Odnu tells this phone while the page
// isn't open.
const SHELL = "odnu-shell";
const FILES = [
  "/",
  "/app.css",
  "/app.mjs",
  "/lines.mjs",
  "/sans.woff2",
  "/symbols.woff2",
  "/icon-192.png",
  "/badge.png",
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

// ---- told that an agent needs you

const windows = () => self.clients.matchAll({ type: "window", includeUncontrolled: true });
/** Safari has every message shown, or takes the permission back. */
const always = /^((?!chrome|android).)*safari/i.test(navigator.userAgent);

self.addEventListener("push", (e) => e.waitUntil(show(e.data?.json() ?? {})));

async function show({ title = "An agent needs you", body = "", id = "", at_ms: timestamp, test = false }) {
  // In front of you, the page says it itself.
  const looking = (await windows()).some((w) => w.visibilityState === "visible");
  if (looking && !test && !always) return;
  await self.registration.showNotification(title, {
    body,
    // A later one about the same terminal takes the place of the one before.
    tag: id || "odnu",
    renotify: true,
    icon: "/icon-192.png",
    badge: "/badge.png",
    // Since when, for one that comes late to a phone that was off.
    timestamp,
    data: { go: id ? `#/t/${encodeURIComponent(id)}` : "#/" },
  });
}

self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  e.waitUntil(open(e.notification.data?.go ?? "#/"));
});

async function open(go) {
  const [here] = await windows();
  if (!here) return self.clients.openWindow(`/${go}`);
  here.postMessage({ go });
  return here.focus();
}
