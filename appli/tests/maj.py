"""Mise a jour depuis la page des versions (une fausse, sur ce PC), et bilan de fin de partie, dans la vraie interface.
usage : py -3 maj.py ; captures dans tmp/maj"""
import asyncio, http.server, os, shutil, subprocess, sys, threading, time
from playwright.async_api import async_playwright
sys.stdout.reconfigure(encoding="utf-8")
ICI = os.path.dirname(os.path.abspath(__file__)); D = os.path.abspath(os.path.join(ICI, "..", "tmp", "maj"))
EXE = os.path.join(ICI, "..", "target", "release", "canape.exe"); SIGNE = os.path.join(ICI, "..", "target", "debug", "examples", "signe.exe")
CLE = os.path.join(os.path.expanduser("~"), ".canape-signature", "cle")
shutil.rmtree(D, ignore_errors=True); os.makedirs(os.path.join(D, "pote"))
MOI, NEUF = os.path.join(D, "pote", "Canape.exe"), os.path.join(D, "neuf.exe")
signe = lambda v, f: subprocess.run([SIGNE, CLE, EXE, v, f], check=True, stdout=subprocess.DEVNULL)
signe("0.0.1", MOI); signe("9.9.9", NEUF)
page = {"exe": b"", "vus": []}
bilan = []


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        page["vus"].append((self.path, self.headers.get("User-Agent")))
        if self.path == "/latest":
            self.send_response(302); self.send_header("Location", "/tag/v9.9.9"); self.end_headers()
        else:
            b = page["exe"] if self.path.endswith("/download/v9.9.9/Canape.exe") else b"page"
            self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass


def verifie(nom, ok, d=""):
    bilan.append(ok); print(("OK    " if ok else "RATE  ") + nom + (f"   [{d}]" if d != "" else ""), flush=True)


async def attend(p, js, s=10):
    for _ in range(int(s * 20)):
        if await p.evaluate(js): return True
        await asyncio.sleep(.05)
    return False


def lance(exe, *a, env={}):
    p = subprocess.Popen([exe, "--sans-fenetre", "--local", *a], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env={**os.environ, "CANAPE_ECOUTE": "127.0.0.1", **env})
    return p, p.stdout.readline().strip()


def ferme(p):
    p.stdin.close()
    try: p.wait(6)
    except subprocess.TimeoutExpired: p.kill()


async def main():
    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page); threading.Thread(target=s.serve_forever, daemon=True).start()
    env = {"CANAPE_MAJ": f"http://127.0.0.1:{s.server_port}", "CANAPE_DOSSIER": os.path.join(D, "pote")}
    async with async_playwright() as pw:
        nav = await pw.chromium.launch(channel="chrome", args=["--autoplay-policy=no-user-gesture-required"])
        a, url = lance(MOI, env=env); p = await nav.new_page(); await p.goto(url)
        bandeau = "!document.getElementById('maj').hidden&&document.getElementById('maj').textContent"
        verifie("la version sortie est annoncee a l'accueil", await attend(p, bandeau), await p.evaluate(bandeau))
        await p.screenshot(path=os.path.join(D, "accueil.png"))
        verifie("rien de perso n'est envoye", all(u == "Canape" for _, u in page["vus"]), page["vus"])
        page["exe"] = open(NEUF, "rb").read()[:-1] + b"x"
        await p.click("#maj .go")
        verifie("une version trafiquee est refusee", await attend(p, "document.getElementById('maj').textContent.includes('signée')"), await p.evaluate(bandeau))
        verifie("et rien n'a bouge", os.listdir(os.path.join(D, "pote")).count("Canape.exe") == 1 and not any(f.endswith((".neuf", ".ancien")) for f in os.listdir(os.path.join(D, "pote"))))
        page["exe"] = open(NEUF, "rb").read()
        await p.click("#maj .go")
        verifie("la vraie s'installe", await attend(p, "document.getElementById('maj').textContent.includes('relance')", 20), await p.evaluate(bandeau))
        verifie("c'est bien la nouvelle", open(MOI, "rb").read() == page["exe"])
        await p.close(); ferme(a)
        a, url = lance(MOI, env=env); p = await nav.new_page(); await p.goto(url); await attend(p, "document.getElementById('ver').textContent!==''")
        verifie("elle s'ouvre, et n'a plus rien a proposer", await p.evaluate("document.getElementById('ver').textContent==='v9.9.9'&&document.getElementById('maj').hidden"))
        ferme(a); s.shutdown()

        # le bilan
        h, uh = lance(EXE, "--mire", env={"CANAPE_DOSSIER": os.path.join(D, "h")}); i, ui = lance(EXE, env={"CANAPE_DOSSIER": os.path.join(D, "i")})
        ph, pi = await nav.new_page(), await nav.new_page()
        await ph.goto(uh); await ph.fill("#n", "Max"); await ph.click("#creer"); await attend(ph, "document.body.classList.contains('hote')")
        inv = await ph.evaluate("info.invitation")
        await ph.click("#screen")
        await pi.goto(ui); await pi.fill("#n", "<b>Lina"); await pi.fill("#c", inv); await pi.click("#go"); await pi.bring_to_front()
        verifie("l'invitee voit l'image", await attend(pi, "document.body.classList.contains('live')", 15))
        await asyncio.sleep(36)
        await ph.bring_to_front(); await ph.evaluate("tx({type:'quitter'})")
        verifie("le bilan s'affiche en partant", await attend(ph, "document.getElementById('bilan').matches(':popover-open')"))
        t = await ph.evaluate("[...document.querySelectorAll('#bilan li')].map(e=>e.innerText)")
        verifie("une ligne par pote, pseudo sans danger", len(t) == 1 and t[0].startswith("<b>Lina"), t)
        await asyncio.sleep(.5); await ph.screenshot(path=os.path.join(D, "bilan.png"))
        ferme(h); ferme(i); await nav.close()
    print("\n%d verifications, %d ratees" % (len(bilan), bilan.count(False)))
asyncio.run(main())
