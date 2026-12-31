// The end of the module of a page: the HTML has the stylesheet of StyleX, and the server sends it
// again before an update that changes it.
{
  let style = document.querySelector("style[data-stylex]");
  let old;
  // After the stylesheets that the app put in the page, as in a build.
  document.head.append(style);
  import.meta.hot.on("unvite:stylex", (css) => {
    // Until the update runs, the page has the classes of the stylesheet before it.
    old?.remove();
    old = style;
    style = old.cloneNode();
    style.textContent = css;
    old.after(style);
  });
  import.meta.hot.on("vite:afterUpdate", () => old?.remove());
}
