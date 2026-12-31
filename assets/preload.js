window.__preload = (files, load) =>
  Promise.all(
    files.map((file) => {
      const href = __URL__,
        css = file.endsWith(".css")
      if (document.querySelector(`link[href="${href}"]`)) return
      const link = document.createElement("link")
      link.rel = css ? "stylesheet" : "modulepreload"
      link.crossOrigin = ""
      link.href = href
      document.head.appendChild(link)
      return (
        css &&
        new Promise((resolve, reject) => {
          link.onload = resolve
          link.onerror = () => reject(new Error("Unable to preload CSS for " + href))
        })
      )
    }),
  )
    .then(load)
    .catch((payload) => {
      const event = new Event("vite:preloadError", { cancelable: true })
      event.payload = payload
      if (window.dispatchEvent(event)) throw payload
      return new Promise(() => {})
    })
