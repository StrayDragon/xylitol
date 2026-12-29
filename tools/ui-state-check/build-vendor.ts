// ~keep
// 确定性构建与防漂移门禁：校验 SPDX 许可白名单与加固 QuickJS 禁令，同步 app/src/vendor/<pkg>/{index.js,index.d.ts,LICENSE.txt}。

import { mkdir } from "node:fs/promises";
import { resolve } from "node:path";

const ALLOWED_SPDX = new Set([
  "MIT",
  "Apache-2.0",
  "ISC",
  "BSD-2-Clause",
  "BSD-3-Clause",
]);

const FORBIDDEN_PATTERNS = [/\beval\s*\(/, /\bnew\s+Function\b/, /\bFunction\s*\(/];

// ~keep lovely-mermaid 依赖 Intl.Segmenter；nsh 0.11 QuickJS 未内置时以纯 JS UAX#29 子集兜底，零 eval/Function/DOM。
const SEGMENTER_FALLBACK = `(function(){
  var g = globalThis;
  var I = g.Intl;
  if (!I) { I = {}; g.Intl = I; }
  if (typeof I.Segmenter === "function") return;
  function isExtend(cp) {
    return (cp >= 0x0300 && cp <= 0x036f) || (cp >= 0x0483 && cp <= 0x0489) ||
      (cp >= 0x0591 && cp <= 0x05bd) || (cp >= 0x0610 && cp <= 0x061a) ||
      (cp >= 0x064b && cp <= 0x065f) || (cp >= 0x0900 && cp <= 0x0903) ||
      (cp >= 0x093a && cp <= 0x094f) || (cp >= 0x0951 && cp <= 0x0957) ||
      (cp >= 0x0962 && cp <= 0x0963) || (cp >= 0x0981 && cp <= 0x0983) ||
      (cp >= 0x09bc && cp <= 0x09cd) || (cp >= 0x0a01 && cp <= 0x0a03) ||
      (cp >= 0x0a3c && cp <= 0x0a4d) || (cp >= 0x0abc && cp <= 0x0acd) ||
      (cp >= 0x0b01 && cp <= 0x0b03) || (cp >= 0x0b3c && cp <= 0x0b4d) ||
      (cp >= 0x0c00 && cp <= 0x0c04) || (cp >= 0x0c3e && cp <= 0x0c4d) ||
      (cp >= 0x0d00 && cp <= 0x0d03) || (cp >= 0x0d3b && cp <= 0x0d4d) ||
      (cp >= 0x0e31 && cp <= 0x0e3a) || (cp >= 0x0e47 && cp <= 0x0e4e) ||
      (cp >= 0x0eb1 && cp <= 0x0ebc) || (cp >= 0x0ec8 && cp <= 0x0ecd) ||
      (cp >= 0x0f18 && cp <= 0x0f19) || (cp >= 0x0f35 && cp <= 0x0f39) ||
      (cp >= 0x0f71 && cp <= 0x0f84) || (cp >= 0x0f86 && cp <= 0x0f87) ||
      (cp >= 0x102b && cp <= 0x103e) || (cp >= 0x1056 && cp <= 0x1059) ||
      (cp >= 0x135d && cp <= 0x135f) || (cp >= 0x1712 && cp <= 0x1714) ||
      (cp >= 0x1732 && cp <= 0x1734) || (cp >= 0x17b4 && cp <= 0x17d3) ||
      (cp >= 0x1ab0 && cp <= 0x1aff) || (cp >= 0x1dc0 && cp <= 0x1dff) ||
      (cp >= 0x200c && cp <= 0x200d) || (cp >= 0x20d0 && cp <= 0x20ff) ||
      (cp >= 0xfe00 && cp <= 0xfe0f) || (cp >= 0xfe20 && cp <= 0xfe2f) ||
      (cp >= 0x1f3fb && cp <= 0x1f3ff) || (cp >= 0xe0100 && cp <= 0xe01ef) ||
      (cp >= 0xe0020 && cp <= 0xe007f) || cp === 0x20e3;
  }
  function isRI(cp) { return cp >= 0x1f1e6 && cp <= 0x1f1ff; }
  function isLVT(cp) {
    return (cp >= 0x1100 && cp <= 0x115f) || (cp >= 0xa960 && cp <= 0xa97c);
  }
  function isV(cp) {
    return (cp >= 0x1160 && cp <= 0x11a7) || (cp >= 0xd7b0 && cp <= 0xd7c6);
  }
  function isT(cp) {
    return (cp >= 0x11a8 && cp <= 0x11ff) || (cp >= 0xd7cb && cp <= 0xd7fb);
  }
  function isSyllable(cp) { return cp >= 0xac00 && cp <= 0xd7a3; }
  function cluster(input) {
    var out = [];
    var i = 0;
    while (i < input.length) {
      var start = i;
      var cp = input.codePointAt(i);
      var ch = String.fromCodePoint(cp);
      i += ch.length;
      if (cp === 13 && input.charCodeAt(i) === 10) {
        ch += "\\n"; i += 1;
        out.push({ segment: ch, index: start, input: input });
        continue;
      }
      var ri = isRI(cp) ? 1 : 0;
      var prev = cp;
      var zwj = false;
      while (i < input.length) {
        var next = input.codePointAt(i);
        var nch = String.fromCodePoint(next);
        if (zwj) {
          ch += nch; i += nch.length; zwj = false; prev = next; continue;
        }
        if (next === 0x200d) {
          ch += nch; i += nch.length; zwj = true; prev = next; continue;
        }
        if (isExtend(next)) {
          ch += nch; i += nch.length; prev = next; continue;
        }
        if (ri === 1 && isRI(next)) {
          ch += nch; i += nch.length; prev = next; ri = 2; continue;
        }
        if ((isLVT(prev) && (isV(next) || isT(next))) ||
            (isV(prev) && isT(next)) ||
            (isSyllable(prev) && (isV(next) || isT(next)))) {
          ch += nch; i += nch.length; prev = next; continue;
        }
        break;
      }
      out.push({ segment: ch, index: start, input: input });
    }
    return out;
  }
  function Segmenter() {}
  Segmenter.prototype.segment = function (input) {
    var rows = cluster(String(input));
    var iterator = rows[Symbol.iterator].bind(rows);
    return { containing: function (index) {
      for (var k = 0; k < rows.length; k++) {
        if (index >= rows[k].index && index < rows[k].index + rows[k].segment.length) return rows[k];
      }
      return undefined;
    }, [Symbol.iterator]: iterator };
  };
  I.Segmenter = Segmenter;
})();
`;

const checkOnly = process.argv.includes("--check");
const here = import.meta.dir;

interface VendorSpec {
  name: string;
  entry: string;
  dtsTemplate: string;
  outName: string;
  prelude?: string;
}

const VENDORS: ReadonlyArray<VendorSpec> = [
  {
    name: "xstate",
    entry: "vendor-xstate-entry.ts",
    dtsTemplate: "types/xstate.d.ts",
    outName: "xstate",
  },
  {
    name: "lovely-mermaid",
    entry: "vendor-lovely-mermaid-entry.ts",
    dtsTemplate: "types/lovely-mermaid.d.ts",
    outName: "lovely-mermaid",
    prelude: SEGMENTER_FALLBACK,
  },
  {
    name: "pele",
    entry: "vendor-pele-entry.ts",
    dtsTemplate: "types/pele.d.ts",
    outName: "pele",
  },
];

interface BuiltVendor {
  name: string;
  version: string;
  licenseId: string;
  bundleLength: number;
  outDir: string;
  files: ReadonlyArray<{ path: string; content: string }>;
}

const builtVendors: BuiltVendor[] = [];

for (const vendor of VENDORS) {
  const entry = resolve(here, vendor.entry);
  const pkgDir = resolve(here, "node_modules", vendor.name);
  const dtsTemplate = resolve(here, vendor.dtsTemplate);
  const outDir = resolve(here, "../../app/src/vendor", vendor.outName);

  const pkgJson = JSON.parse(await Bun.file(resolve(pkgDir, "package.json")).text()) as {
    name: string;
    version: string;
    license?: string;
  };

  const licenseId = pkgJson.license ?? "UNKNOWN";
  if (!ALLOWED_SPDX.has(licenseId)) {
    console.error(
      `Disallowed SPDX license "${licenseId}" for ${pkgJson.name}@${pkgJson.version}; allowed: ${Array.from(ALLOWED_SPDX).join(", ")}`,
    );
    process.exit(1);
  }

  const licenseRaw = await Bun.file(resolve(pkgDir, "LICENSE")).text();
  const licenseText = `${licenseRaw.replace(/\r?\n/g, "\n").trimEnd()}\n`;
  const firstCopyright =
    licenseText
      .split(/\r?\n/)
      .find((line) => /copyright/i.test(line))
      ?.trim() ?? `${pkgJson.name} contributors`;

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

  const bundleBody = await built.outputs[0].text();
  for (const pattern of FORBIDDEN_PATTERNS) {
    if (pattern.test(bundleBody)) {
      console.error(`Forbidden dynamic code construct matched ${pattern} in ${pkgJson.name} bundle`);
      process.exit(1);
    }
  }

  const jsHeader = `/*!\n * @generated by tools/ui-state-check/build-vendor.ts — DO NOT EDIT MANUALLY.\n * Package: ${pkgJson.name}@${pkgJson.version}\n * License: ${licenseId} (${firstCopyright}; full text in LICENSE.txt)\n * Rebuild: just app-vendor\n */\n`;
  const dtsHeader = `// @generated by tools/ui-state-check/build-vendor.ts — DO NOT EDIT MANUALLY.\n// Source: tools/ui-state-check/${vendor.dtsTemplate} (${pkgJson.name}@${pkgJson.version}, ${licenseId})\n// Rebuild: just app-vendor\n\n`;

  const dtsRaw = (await Bun.file(dtsTemplate).text()).replace(
    /^\/\/ ~keep\r?\n\/\/.*\r?\n\r?\n/,
    "",
  );
  const prelude = vendor.prelude ? `${vendor.prelude}` : "";

  builtVendors.push({
    name: pkgJson.name,
    version: pkgJson.version,
    licenseId,
    bundleLength: bundleBody.length,
    outDir,
    files: [
      { path: resolve(outDir, "index.js"), content: `${jsHeader}${prelude}${bundleBody}` },
      { path: resolve(outDir, "index.d.ts"), content: `${dtsHeader}${dtsRaw}` },
      { path: resolve(outDir, "LICENSE.txt"), content: licenseText },
    ],
  });
}

if (checkOnly) {
  let drifted = false;
  for (const vendor of builtVendors) {
    for (const file of vendor.files) {
      const f = Bun.file(file.path);
      const exists = await f.exists();
      const actual = exists ? await f.text() : null;
      if (actual !== file.content) {
        console.error(`Vendor drift detected: ${file.path} (run \`just app-vendor\` to resync)`);
        drifted = true;
      }
    }
  }
  if (drifted) process.exit(1);
  for (const vendor of builtVendors) {
    console.log(`Vendor check passed (${vendor.name}@${vendor.version}, ${vendor.licenseId}, 3 files)`);
  }
  process.exit(0);
}

for (const vendor of builtVendors) {
  await mkdir(vendor.outDir, { recursive: true });
  for (const file of vendor.files) {
    await Bun.write(file.path, file.content);
  }
  console.log(
    `Synced ${vendor.outDir} (${vendor.name}@${vendor.version}, ${vendor.licenseId}, ${vendor.bundleLength} B minified, hardened QuickJS safe)`,
  );
}
