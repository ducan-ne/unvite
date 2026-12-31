// Runs in the page /copy.
document.querySelector("[data-copy]")?.addEventListener("click", async () => {
  const { copy } = await import("../copy")
  await copy(location.href)
})
