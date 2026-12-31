return function(options)
  return {
    html = function(_, html, name)
      return (html:gsub("<title>", "<title>" .. name .. ": "))
    end,
    finish = function(ctx)
      local file = path.join(ctx.out_dir, "manifest.json")
      local manifest = json.decode(ctx.read(file))
      manifest.externally_connectable = { matches = { options.origin .. "/*" } }
      ctx.write(file, json.encode(manifest))
    end,
  }
end
