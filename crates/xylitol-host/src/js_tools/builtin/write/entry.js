const path = args && args.path;
const content = args && args.content;
if (typeof path !== 'string' || path.length === 0) {
  throw new Error('write requires non-empty `path`');
}
if (typeof content !== 'string') {
  throw new Error('write requires string `content`');
}
const request = { path, content };
if (args.create_dirs !== undefined) request.create_dirs = args.create_dirs;
if (args.atomic !== undefined) request.atomic = args.atomic;
return await host.fs.write(request);
