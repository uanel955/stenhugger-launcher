"""Lader en rigtig launcher opdatere sig selv fra en lille server på maskinen og prøver at snyde den.

    python tools/proev_opdatering.py stenhugger.exe     (bygget med --features selftest)
"""
import functools, http.server, json, os, shutil, subprocess, sys, tempfile, threading, time
from pathlib import Path
from udgiv import make, public_key

exe, box = Path(sys.argv[1]).read_bytes(), Path(tempfile.mkdtemp(prefix='sh-opdatering-'))
def new_key(name):
    subprocess.run(['openssl', 'genpkey', '-algorithm', 'ed25519', '-out', str(box / name)], check=True, capture_output=True)
    return box / name
key, thief = new_key('ny.pem'), new_key('tyv.pem')
new = exe + b'ny udgave'  # en rigtig .exe må gerne have noget efter sig
asked = []

class Server(http.server.SimpleHTTPRequestHandler):
    def translate_path(self, path): asked.append(path); return super().translate_path('/' + path.split('/')[1] + '/' + path.rsplit('/', 1)[1])
    def log_message(self, *a): pass
server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Server, directory=str(box / 'www')))
threading.Thread(target=server.serve_forever, daemon=True).start()

def running(path):
    r = subprocess.run(['powershell', '-NoProfile', '-Command', f"Get-Process Stenhugger -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -eq '{path}' }} | ForEach-Object {{ $_.Id }}"], capture_output=True, text=True)
    return [int(x) for x in r.stdout.split()]

def wait(what, seconds=25):
    end = time.time() + seconds
    while time.time() < end:
        if what(): return True
        time.sleep(.2)
    return False

def case(name, signer, offered, change, updated):
    files = make(box / 'www' / name, offered, '9.9.9', signer)
    if change: files[0].write_bytes(change(offered))
    home = box / name; home.mkdir()
    app = home / 'Stenhugger.exe'; app.write_bytes(exe)
    env = {**os.environ, 'STENHUGGER_HOME': str(home / 'data'), 'STENHUGGER_PROEVE_ADRESSE': f'http://127.0.0.1:{server.server_port}/{name}', 'STENHUGGER_PROEVE_NOEGLE': public_key(key)}
    first = subprocess.Popen([str(app), '--opdater'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        if updated:
            ok = wait(lambda: app.exists() and app.stat().st_size == len(new)) and wait(lambda: first.poll() is not None) and wait(lambda: sorted(p.name for p in home.iterdir()) == ['Stenhugger.exe', 'data'])
            ok = ok and app.read_bytes() == new and wait(lambda: running(app)) and first.pid not in running(app)
        else:
            last = '/opdatering.sig' if signer != key else '/Stenhugger.exe'
            ok = wait(lambda: any(p.startswith(f'/{name}/') and p.endswith(last) for p in asked))
            time.sleep(3)
            ok = ok and first.poll() is None and app.read_bytes() == exe and sorted(p.name for p in home.iterdir()) == ['Stenhugger.exe', 'data'] and running(app) == [first.pid]
            if signer != key: ok = ok and not any(p.startswith(f'/{name}/') and p.endswith('.exe') for p in asked)
        print('ok  ' if ok else 'FEJL', name, [] if ok else (sorted(p.name for p in home.iterdir()), first.poll(), running(app)), flush=True)
        return ok
    finally:
        for pid in running(app): subprocess.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
        wait(lambda: not running(app), 5)

def start_menu():
    """Lægger sig selv i en Start-menu i en midlertidig mappe og åbner igen derfra."""
    home = box / 'start-menu'; home.mkdir()
    app = home / 'Hentet' / 'Stenhugger.exe'; app.parent.mkdir(); app.write_bytes(exe)
    env = {**os.environ, 'STENHUGGER_HOME': str(home / 'data'), 'LOCALAPPDATA': str(home / 'Local'), 'APPDATA': str(home / 'Æøå Roaming'), 'STENHUGGER_PROEVE_ADRESSE': 'http://127.0.0.1:9', 'STENHUGGER_PROEVE_NOEGLE': '00'}
    placed, link = home / 'Local/Programs/Stenhugger/Stenhugger.exe', home / 'Æøå Roaming/Microsoft/Windows/Start Menu/Programs/Stenhugger.lnk'
    first = subprocess.Popen([str(app), '--laeg-paa-plads'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        ok = wait(lambda: first.poll() is not None) and wait(lambda: running(placed)) and placed.read_bytes() == exe and app.exists() and link.exists()
        ok = ok and any(str(placed).split('sh-opdatering-')[1].encode(c) in link.read_bytes() for c in ('utf-16-le', 'ascii'))
        print('ok  ' if ok else 'FEJL', 'start-menu', [] if ok else (first.poll(), running(placed), [str(p.relative_to(home)) for p in home.rglob('*.*')]), flush=True)
        return ok
    finally:
        for pid in running(app) + running(placed): subprocess.run(['taskkill', '/F', '/PID', str(pid)], capture_output=True)
        wait(lambda: not running(placed), 5)

def appdata():
    """Finder data det gamle sted og flytter dem til AppData, før den åbner."""
    home = box / 'appdata'; home.mkdir()
    app = home / 'Stenhugger.exe'; app.write_bytes(exe)
    world = 'instances/Hjem/saves/Verden/level.dat'
    (home / '.stenhugger' / world).parent.mkdir(parents=True); (home / '.stenhugger' / world).write_bytes(b'verden')
    (home / '.stenhugger/instances.json').write_text(json.dumps([{'id': 'a', 'name': 'Hjem', 'mc': '1.21.11', 'loader': 'fabric', 'memoryMb': 4096, 'folder': 'Hjem'}]), 'utf8')
    env = {**os.environ, 'USERPROFILE': str(home), 'APPDATA': str(home / 'Roaming'), 'STENHUGGER_PROEVE_ADRESSE': 'http://127.0.0.1:9', 'STENHUGGER_PROEVE_NOEGLE': '00'}
    env.pop('STENHUGGER_HOME', None)
    held = open(home / '.stenhugger/instances.json', 'rb'); threading.Timer(1.5, held.close).start()  # optaget, mens den starter
    p = subprocess.Popen([str(app)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        new = home / 'Roaming/.stenhugger'
        ok = wait(lambda: (new / 'versions/manifest.json').exists()) and (new / world).read_bytes() == b'verden' and not (home / '.stenhugger').exists() and p.poll() is None
        print('ok  ' if ok else 'FEJL', 'appdata', [] if ok else (p.poll(), [str(x.relative_to(home)) for x in home.rglob('*')][:30]), flush=True)
        return ok
    finally:
        p.kill(); wait(lambda: not running(app), 5)

results = [
    appdata(),
    start_menu(),
    case('rigtig', key, new, None, True),
    case('forkert-underskrift', thief, new, None, False),
    case('byttet-program', key, new, lambda d: d[:-1] + b'X', False),
    case('kan-ikke-starte', key, b'ikke et program' * 100, None, False),
]
server.shutdown()
shutil.rmtree(box, ignore_errors=True)
sys.exit(0 if all(results) else 1)
