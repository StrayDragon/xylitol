const command = args && args.command;
if (typeof command !== 'string' || command.trim().length === 0) {
  throw new Error('bash requires non-empty `command`');
}
const request = { command };
for (const key of ['cwd', 'env', 'timeout_ms']) {
  if (args[key] !== undefined) request[key] = args[key];
}
const receipt = await host.exec(request);
return {
  __xylitol_tool_result: {
    is_error: Boolean(
      receipt.timed_out || (receipt.exit_code !== null && receipt.exit_code !== 0)
    ),
    exit_code:
      typeof receipt.exit_code === 'number'
        ? receipt.exit_code
        : receipt.timed_out
          ? 124
          : 0,
    output: receipt,
  },
};
