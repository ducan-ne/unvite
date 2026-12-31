-- Dates from the pages, and the home page, which the Worker renders.
return {
  sitemap = function(ctx, pages)
    for _, page in ipairs(pages) do
      page.lastmod = page.html:match('property="article:modified_time" content="([^"]+)"')
    end
    table.insert(pages, { path = "/" })
  end,
}
