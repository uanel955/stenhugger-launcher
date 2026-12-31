"""Samler licenserne for alt, der er bygget ind i Stenhugger, i assets/licenser.txt.

Kør den igen, når Cargo.lock ændrer sig:  python3 tools/licenser.py [mappen med Cargo.toml]
"""
import json, re, subprocess, sys
from pathlib import Path

root = Path(sys.argv[1] if len(sys.argv) > 1 else '.')
TARGET = 'x86_64-pc-windows-gnu' if '--gnu' in sys.argv else 'x86_64-pc-windows-msvc'
meta = json.loads(subprocess.run(['cargo', 'metadata', '--format-version', '1', '--filter-platform', TARGET], cwd=root, capture_output=True, check=True).stdout)
packages = {p['id']: p for p in meta['packages']}
nodes = {n['id']: n for n in meta['resolve']['nodes']}

# Kun det, der ender i programmet: ikke værktøjer, der bruges under bygningen.
used, todo = set(), [meta['resolve']['root']]
while todo:
    i = todo.pop()
    if i in used: continue
    used.add(i)
    todo += [d['pkg'] for d in nodes[i]['deps'] if any(k['kind'] is None for k in d['dep_kinds'])]
used.remove(meta['resolve']['root'])

texts, apache, missing = {}, None, []
for p in sorted((packages[i] for i in used), key=lambda p: (p['name'], p['version'])):
    home, name = Path(p['manifest_path']).parent, f"{p['name']} {p['version']}"
    lic = p['license'] or ''
    files = [f for f in sorted(home.iterdir()) if f.is_file() and re.match(r'(?i)(licen[sc]e|copying|notice|unlicense)', f.name)]
    files += sorted(home.glob('fonts/*.txt'))
    full = [f for f in files if 'Apache License' in f.read_text('utf8', 'replace')[:400]]
    if full and not apache: apache = full[0].read_text('utf8', 'replace').strip()
    own = [f for f in files if f not in full]
    for f in own: texts.setdefault(re.sub(r'\s+', ' ', f.read_text('utf8', 'replace')).strip(), [f.read_text('utf8', 'replace').strip(), []])[1].append(name)
    if (full and not own) or (not own and 'Apache-2.0' in lic) or 'Apache-2.0 AND' in lic: texts.setdefault('apache', [None, []])[1].append(name)
    elif not own: missing.append(f'{name} ({lic}) {p["repository"]}')
texts['apache'][0] = apache

out = ['Stenhugger. Copyright (C) 2026 uanel955. Fri software under GNU General Public License version 3, uden nogen garanti.\nKildekoden: https://github.com/uanel955/stenhugger-launcher\nLicensen står nederst.',
    'Stenhugger bruger open source-programmer fra andre. Her er deres licenser.', 'Rusts standardbibliotek er også med, under MIT eller Apache License 2.0. Copyright The Rust Project Developers.']
if missing: out.append('Uden egen licenstekst i pakken:\n' + '\n'.join(missing))
for text, names in sorted(texts.values(), key=lambda t: t[1][0]): out.append('=' * 78 + '\n' + ', '.join(dict.fromkeys(names)) + '\n' + '=' * 78 + '\n\n' + text)
out.append('=' * 78 + '\nStenhugger\n' + '=' * 78 + '\n\n' + (root / 'LICENSE').read_text('utf8').strip())
(root / 'assets' / 'licenser.txt').write_text('\n\n'.join(out) + '\n', 'utf8')
print(len(used), 'pakker,', len(texts), 'tekster. Uden tekst:', missing)
