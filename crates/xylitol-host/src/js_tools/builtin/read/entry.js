const path = args && args.path;
if (typeof path !== 'string' || path.length === 0) {
  throw new Error('read requires non-empty `path`');
}
const request = { path };
for (const key of ['offset_lines', 'limit_lines', 'max_bytes', 'spill_to_cas']) {
  if (args[key] !== undefined) request[key] = args[key];
}
return await host.fs.read(request);
