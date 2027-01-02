// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

// Keeps the page itself, so that it can say that the Mac is not there. A
// browser runs this over a protected address only. Nothing of the film is
// kept.
const HELD = 'tarvelo-2';
const PAGE = ['/', '/app.js', '/app.css', '/icon.png'];
self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(HELD).then((held) => held.addAll(PAGE)).then(() => self.skipWaiting()));
});
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));
self.addEventListener('fetch', (event) => {
  const path = new URL(event.request.url).pathname;
  if (event.request.method !== 'GET' || !PAGE.includes(path)) return;
  // The Mac's own first: it may be a newer program.
  event.respondWith(
    fetch(event.request)
      .then((fresh) => {
        const copy = fresh.clone();
        caches.open(HELD).then((held) => held.put(path, copy));
        return fresh;
      })
      .catch(() => caches.match(path)),
  );
});
