const pattern = args && args.pattern;
if (typeof pattern !== 'string' || pattern.length === 0) {
  throw new Error('glob requires non-empty `pattern`');
}
const request = { pattern };
if (args.cwd !== undefined) request.cwd = args.cwd;
if (args.max_results !== undefined) request.max_results = args.max_results;
return await host.fs.glob(request);
