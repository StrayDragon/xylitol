#!/usr/bin/env python3
"""Graph anchor gate prototype v2.

- hard: @state / @decision_table must have a code anchor.
- soft: @flow / @nodes missing anchor is a warning.
- dangling: anchor req not present, or (req, name) not matching any block -> always error.
- --root: scan one llmanspec instance root (specs + code under it); anchors owned
  by another root are counted as foreign, not dangling.

Exit codes:
  0: pass (warn mode, or strict with no hard gaps)
  1: hard gaps in strict mode, or dangling anchors
"""
import argparse
import json
import re
import sys
from pathlib import Path

GRAPH_TAG = re.compile(r'^@(state|flow|decision_table|nodes)$')
OUTLINE = re.compile(r'^场景大纲:\s*(.+?)\s*$')
REQ = re.compile(r'^@req:(r\d+)')
ANCHOR = re.compile(r'@llmanspec:req:(r\d+)(?:#("[^"]+"|\S+))?')


def rel(path: Path, repo: Path) -> str:
    try:
        return str(path.relative_to(repo))
    except ValueError:
        return str(path)


def req_owners(repo: Path) -> dict[str, Path]:
    owners: dict[str, Path] = {}
    for specs in repo.rglob('llmanspec/specs'):
        root = specs.parent
        for f in specs.glob('**/*.feature'):
            for ln in f.read_text(encoding='utf-8').splitlines():
                m = REQ.match(ln.strip())
                if m and m.group(1) not in owners:
                    owners[m.group(1)] = root
    return owners


def add_anchors(anchors, file: Path, repo: Path):
    for n, ln in enumerate(file.read_text(encoding='utf-8', errors='ignore').splitlines(), 1):
        for m in ANCHOR.finditer(ln):
            name = m.group(2)
            if name:
                name = name.strip('"')
            anchors.append({
                'file': rel(file, repo),
                'line': n,
                'req': m.group(1),
                'name': name,
            })


def parse_nodes_refs(file: Path, lines, start: int, repo: Path):
    refs = []
    header = None
    ref_idx = None
    for i in range(start, len(lines)):
        s = lines[i].strip()
        if not s.startswith('|'):
            if header is not None:
                break
            continue
        cells = [c.strip() for c in s.strip('|').split('|')]
        if header is None:
            header = cells
            if '引用' not in header:
                break
            ref_idx = header.index('引用')
            continue
        if ref_idx is None or ref_idx >= len(cells):
            continue
        raw = cells[ref_idx]
        if not raw or raw in ('—', '-', '*'):
            continue
        m = re.match(r'@req:(r\d+)(?:#("[^"]+"|\S+))?', raw)
        name = m.group(2) if m else None
        if name:
            name = name.strip('"')
        refs.append({
            'file': rel(file, repo),
            'line': i + 1,
            'raw': raw,
            'req': m.group(1) if m else '',
            'name': name,
        })
    return refs


def scan(repo: Path, root: Path):
    blocks = []
    refs = []
    for f in sorted((root / 'llmanspec/specs').glob('**/*.feature')):
        cap = f.parent.name if f.parent.name != 'specs' else f.stem
        cur = None
        lines = f.read_text(encoding='utf-8').splitlines()
        for i, ln in enumerate(lines):
            s = ln.strip()
            m = REQ.match(s)
            if m:
                cur = m.group(1)
            m = GRAPH_TAG.match(s)
            if m and i + 1 < len(lines):
                o = OUTLINE.match(lines[i + 1].strip())
                if o:
                    blocks.append({
                        'cap': cap, 'req': cur, 'tag': m.group(1),
                        'name': o.group(1).strip('"'),
                        'file': rel(f, repo),
                    })
                    if m.group(1) == 'nodes':
                        j = i + 1
                        while j < len(lines) and not lines[j].strip().startswith('例子:'):
                            j += 1
                        if j < len(lines):
                            refs.extend(parse_nodes_refs(f, lines, j + 1, repo))
    anchors = []
    for name in ('crates', 'src', 'plugins', 'tests', 'scripts', 'examples'):
        base = root / name
        if not base.is_dir():
            continue
        patterns = ('*.rs', '*.py') if name in ('tests', 'scripts') else ('*.rs',)
        for pattern in patterns:
            for f in base.rglob(pattern):
                add_anchors(anchors, f, repo)
    justfile = root / 'justfile'
    if justfile.is_file():
        add_anchors(anchors, justfile, repo)
    return blocks, anchors, refs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--repo', default='.')
    ap.add_argument(
        '--root',
        default='.',
        help='llmanspec instance root to scan (default: repo root); '
             'e.g. crates/xylitol-tui or plugins/xylitol-official-plugin-provider-openai',
    )
    ap.add_argument('--mode', choices=['warn', 'strict'], default='warn')
    ap.add_argument('--json', action='store_true')
    ap.add_argument('--check', action='store_true', help='non-mutating gate mode (default warn)')
    ap.add_argument('--verbose', action='store_true')
    a = ap.parse_args()
    repo = Path(a.repo).resolve()
    root = Path(a.root)
    if not root.is_absolute():
        root = (repo / root).resolve()
    specs_dir = root / 'llmanspec/specs'
    if not specs_dir.is_dir():
        ap.error(f'no llmanspec/specs under root: {root}')
    blocks, anchors, refs = scan(repo, root)
    block_reqs = {b['req'] for b in blocks}
    block_pairs = {(b['req'], b['name']) for b in blocks}
    req_owner = req_owners(repo)
    foreign = [
        an for an in anchors
        if an['req'] not in block_reqs
        and an['req'] in req_owner
        and req_owner[an['req']] != root
    ]
    anchors = [
        an for an in anchors
        if an['req'] in block_reqs
        or an['req'] not in req_owner
        or req_owner[an['req']] == root
    ]
    by_req = {}
    for an in anchors:
        by_req.setdefault(an['req'], []).append(an)
    for b in blocks:
        b['anchors'] = [
            f"{an['file']}:{an['line']}"
            for an in by_req.get(b['req'], [])
            if not an['name'] or an['name'] == b['name']
        ]
    missing = [b for b in blocks if not b['anchors']]
    hard = [b for b in missing if b['tag'] in ('state', 'decision_table')]
    soft = [b for b in missing if b['tag'] in ('flow', 'nodes')]
    dangling = [
        an
        for an in anchors
        if an['req'] not in block_reqs
        or (an['name'] and (an['req'], an['name']) not in block_pairs)
    ]
    dangling_refs = []
    for ref in refs:
        if not ref['req'] or ref['req'] not in block_reqs:
            dangling_refs.append(ref)
            continue
        candidates = [
            b for b in blocks
            if b['req'] == ref['req']
            and (not ref['name'] or b['name'] == ref['name'])
        ]
        if not candidates or all(b['tag'] not in ('flow', 'state') for b in candidates):
            dangling_refs.append(ref)
    failed = bool(dangling) or bool(dangling_refs) or (a.mode == 'strict' and bool(hard))
    if a.json:
        print(json.dumps({
            'mode': a.mode,
            'root': rel(root, repo),
            'blocks': len(blocks),
            'anchors': len(anchors),
            'foreignCount': len(foreign),
            'anchored': len(blocks) - len(missing),
            'missing': len(missing),
            'hardCount': len(hard),
            'softCount': len(soft),
            'danglingCount': len(dangling),
            'danglingRefCount': len(dangling_refs),
            'hard': [
                {'cap': b['cap'], 'req': b['req'], 'tag': b['tag'], 'name': b['name'], 'file': b['file']}
                for b in hard
            ],
            'soft': [
                {'cap': b['cap'], 'req': b['req'], 'tag': b['tag'], 'name': b['name'], 'file': b['file']}
                for b in soft
            ],
            'dangling': [
                {'file': an['file'], 'line': an['line'], 'req': an['req'], 'name': an['name']}
                for an in dangling
            ],
            'danglingRefs': dangling_refs,
            'failed': failed,
        }, ensure_ascii=False, indent=2))
    else:
        if a.verbose or failed:
            print(
                f"mode={a.mode} blocks={len(blocks)} anchors={len(anchors)} "
                f"foreign={len(foreign)} "
                f"anchored={len(blocks) - len(missing)} missing={len(missing)} "
                f"hard={len(hard)} soft={len(soft)} dangling={len(dangling)} "
                f"danglingRefs={len(dangling_refs)} failed={failed}"
            )
        for b in hard:
            print(f"  HARD {b['cap']} {b['req']} {b['tag']} {b['name']}")
        for ref in dangling_refs:
            print(f"  REF {ref['file']}:{ref['line']} {ref['raw']}")
        if a.verbose and not failed:
            print("ok: graph anchor gate (warn mode; hard gaps are warnings)")
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()
