"""Bygger tællermodden til assets: én fil til 26.x og én til 1.21.x.
Brug: byg.py <javac> <Minecraft 26.4.1's jar> <mappe med Fabrics biblioteker>"""
import glob, os, subprocess, sys, tempfile, zipfile
here = os.path.dirname(os.path.abspath(__file__))
javac, game, libs = sys.argv[1:4]
libs = glob.glob(os.path.join(libs, "**", "*.jar"), recursive=True)
find = lambda d, p: sorted(glob.glob(os.path.join(here, d, "**", p), recursive=True))
def compile(out, files, *cp): subprocess.run([javac, "--release", "21", "-proc:none", "-nowarn", "-encoding", "UTF-8", "-d", out, "-cp", os.pathsep.join([*cp, *libs]), *files], check=True)
for code, name, versions in (("src", "26", ">=26.1 <27"), ("old", "1.21", ">=1.21 <1.22")):
    with tempfile.TemporaryDirectory() as out, tempfile.TemporaryDirectory() as stubs:
        mc = [] if code == "old" else [game]
        compile(stubs, find("stubs" if code == "old" else "stubs-26", "*.java"), *mc)
        compile(out, find(code, "*.java") + find("common", "*.java"), stubs, *mc)
        files = {os.path.relpath(f, out).replace("\\", "/"): open(f, "rb").read() for f in glob.glob(os.path.join(out, "**", "*.class"), recursive=True)}
        for f in find("src", "*.json"): files[os.path.basename(f)] = open(f, "rb").read().replace(b"VERSIONS", versions.encode())
        files["assets/stenhugger-counter/icon.png"] = open(os.path.join(here, "src", "icon.png"), "rb").read()
        files["LICENSE"] = open(os.path.join(here, "..", "LICENSE"), "rb").read()
        with zipfile.ZipFile(os.path.join(here, "..", "assets", f"stenhugger-fps-cps-{name}.jar"), "w") as z:
            for n in sorted(files):  # fast tidspunkt, så samme kode altid giver samme fil
                z.writestr(zipfile.ZipInfo(n, (2027, 1, 1, 0, 0, 0)), files[n], zipfile.ZIP_DEFLATED)
