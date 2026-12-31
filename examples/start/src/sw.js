const PAGE = "page-__REVISION__"
self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(PAGE).then((cache) => cache.add("/_shell")))
})
