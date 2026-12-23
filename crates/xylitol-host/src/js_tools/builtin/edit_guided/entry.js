const path = args && args.path;
const oldText = args && args.old_text;
const newText = args && args.new_text;
if (typeof path !== 'string' || path.length === 0) {
  throw new Error('edit requires non-empty `path`');
}
if (typeof oldText !== 'string' || oldText.length === 0) {
  throw new Error('edit requires non-empty `old_text`');
}
if (typeof newText !== 'string') {
  throw new Error('edit requires string `new_text`');
}
const read = await host.fs.read({ path, max_bytes: 1024 * 1024 });
if (read.truncated) {
  throw new Error('edit target is truncated or too large');
}
const first = read.content.indexOf(oldText);
if (first < 0) {
  return { changed: false, guided: true, path, reason: 'old_text not found' };
}
const second = read.content.indexOf(oldText, first + oldText.length);
if (second >= 0) {
  throw new Error('old_text must match exactly once');
}
const line = read.content.slice(0, first).split('\n').length;
if (args.dry_run === true) {
  return { changed: false, planned: true, guided: true, path, line };
}
const updated = read.content.slice(0, first) + newText + read.content.slice(first + oldText.length);
const written = await host.fs.write({ path, content: updated, create_dirs: false, atomic: true });
return { changed: true, guided: true, path: written.path, line, bytes_written: written.bytes_written };
