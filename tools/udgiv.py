"""Gør en udgave klar og lægger den på GitHub, så alle får den tilbudt i launcheren.

    python tools/udgiv.py Stenhugger.exe             laver filerne i target/udgave og kontrollerer dem
    python tools/udgiv.py Stenhugger.exe --udgiv     lægger dem også på GitHub

Den hemmelige nøgle ligger i ~/.stenhugger-noegle/opdatering.pem. Uden den kan ingen få flere opdateringer.
"""
import hashlib, json, re, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
KEY = Path.home() / '.stenhugger-noegle' / 'opdatering.pem'
REPO = 'uanel955/stenhugger'

def public_key(key): return subprocess.run(['openssl', 'pkey', '-in', str(key), '-pubout', '-outform', 'DER'], capture_output=True, check=True).stdout[-32:].hex()

def make(out, data, version, key):
    """Programmet, beskrivelsen og underskriften i mappen `out`."""
    out.mkdir(parents=True, exist_ok=True)
    (out / 'Stenhugger.exe').write_bytes(data)
    text = out / 'opdatering.json'
    text.write_text(json.dumps({'version': version, 'size': len(data), 'sha256': hashlib.sha256(data).hexdigest()}), 'utf8')
    subprocess.run(['openssl', 'pkeyutl', '-sign', '-rawin', '-inkey', str(key), '-in', str(text), '-out', str(out / 'opdatering.sig')], check=True)
    return [out / n for n in ('Stenhugger.exe', 'opdatering.json', 'opdatering.sig')]

def main():
    exe = Path(sys.argv[1])
    version = re.search(r'^version = "([\d.]+)"', (ROOT / 'Cargo.toml').read_text('utf8'), re.M)[1]
    data = exe.read_bytes()
    known = re.search(r'const KEY: &str = "(\w+)"', (ROOT / 'src/update.rs').read_text('utf8'))[1]
    if public_key(KEY) != known: sys.exit('Nøglen passer ikke til den, launcheren kender.')
    if f'Stenhugger/{version}'.encode() not in data: sys.exit(f'{exe} er ikke version {version}. Byg den igen.')
    if b'STENHUGGER_PROEVE_NOEGLE' in data: sys.exit(f'{exe} er prøveudgaven og må ikke udgives.')
    # Byggeværktøjet skriver mapper fra maskinen ind i programmet, og dermed brugernavnet. GitHubs egen maskine er i orden.
    private = re.search(rb'(?i)(/home/|/users/|[a-z]:[\\/]users[\\/])(?!runneradmin)[\w.-]+', data)
    if private: sys.exit(f'{exe} indeholder en privat sti: {private[0].decode()}. Byg med RUSTFLAGS="--remap-path-prefix=$HOME=.".')
    out = ROOT / 'target' / 'udgave'
    shutil.rmtree(out, ignore_errors=True)
    files = make(out, data, version, KEY)
    print(f'Version {version} er klar i {out}')
    if '--udgiv' in sys.argv:
        subprocess.run(['gh', 'release', 'create', f'v{version}', *map(str, files), '-R', REPO, '--title', f'Stenhugger {version}', '--notes', 'Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.'], check=True)

if __name__ == '__main__': main()
