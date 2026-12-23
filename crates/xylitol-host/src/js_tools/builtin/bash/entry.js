const command = args && args.command;
if (typeof command !== 'string' || command.trim().length === 0) {
  throw new Error('bash requires non-empty `command`');
}
const request = { command };
for (const key of ['cwd', 'env', 'timeout_ms']) {
  if (args[key] !== undefined) request[key] = args[key];
}
return await host.exec(request);
