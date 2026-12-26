// ~keep
// 确定性构建 app/src/vendor/xstate.js：从锁定 bun.lock 打包 XState v5 纯转换子集，并机械守卫加固 QuickJS 禁令（零 eval / Function）。

import { mkdir } from "node:fs/promises";
import { dirname, resolve } from "node:path";

const here = import.meta.dir;
const entry = resolve(here, "vendor-xstate-entry.ts");
const outFile = resolve(here, "../../app/src/vendor/xstate.js");

await mkdir(dirname(outFile), { recursive: true });

const built = await Bun.build({
  entrypoints: [entry],
  target: "browser",
  format: "esm",
  minify: true,
  sourcemap: "none",
});

if (!built.success) {
  for (const log of built.logs) {
    console.error(log);
  }
  process.exit(1);
}

const code = await built.outputs[0].text();

const forbidden = [/\beval\s*\(/, /\bnew\s+Function\b/, /\bFunction\s*\(/];
for (const pattern of forbidden) {
  if (pattern.test(code)) {
    console.error(`Forbidden dynamic code construct matched ${pattern} in ${outFile}`);
    process.exit(1);
  }
}

await Bun.write(outFile, code);
console.log(`Built ${outFile} (${code.length} bytes, hardened QuickJS safe)`);
