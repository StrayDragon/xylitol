const pattern = args && args.pattern;
if (typeof pattern !== 'string' || pattern.length === 0) {
  throw new Error('grep requires non-empty `pattern`');
}
const request = { pattern };
for (const key of ['path', 'glob', 'regex', 'max_matches', 'context_lines']) {
  if (args[key] !== undefined) request[key] = args[key];
}
return await host.fs.search(request);
