"""Rassemble les licences des bibliothèques contenues dans Canape.exe. usage : py -3 licences.py > ../LICENCES-TIERCES.txt"""
import json, os, subprocess, sys, glob, hashlib
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
ICI = os.path.dirname(os.path.abspath(__file__))
def c(*a): return subprocess.run(["cargo", *a], cwd=ICI, capture_output=True, text=True, encoding="utf-8", check=True).stdout
arbre = {tuple(l.split()[:2]) for l in c("tree", "-p", "canape", "-e", "normal", "--prefix", "none", "--target", "x86_64-pc-windows-msvc").splitlines() if l.strip()}
textes, sans = {}, []
print("Canapé contient ces bibliothèques. Merci à leurs auteurs.\n")
for p in sorted(json.loads(c("metadata", "--format-version", "1"))["packages"], key=lambda p: p["name"]):
    if (p["name"], "v" + p["version"]) not in arbre or not p["source"]: continue
    print(f'{p["name"]} {p["version"]} - {p["license"]} - {p["repository"] or ""}')
    d = os.path.dirname(p["manifest_path"]); l = [f for m in ("LICEN*", "COPYING*", "NOTICE*") for f in glob.glob(os.path.join(d, m)) if os.path.isfile(f)]
    if not l: sans.append(p["name"])
    for f in l:
        t = open(f, encoding="utf-8", errors="replace").read().strip(); textes.setdefault(hashlib.sha1(" ".join(t.split()).encode()).digest(), (t, []))[1].append(p["name"])
for t, noms in textes.values(): print("\n" + "=" * 100 + "\n" + ", ".join(sorted(set(noms))) + "\n" + "=" * 100 + "\n" + t)
print("sans fichier de licence :", ", ".join(sans), file=sys.stderr)
