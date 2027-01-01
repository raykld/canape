"""La vraie interface dans Chrome sans fenetre, branchee sur de vraies copies de l'appli (image = mire).
usage : py -3 interface.py [release] ; captures dans tmp/interface"""
import asyncio, os, subprocess, sys
import psutil
from playwright.async_api import async_playwright

sys.stdout.reconfigure(encoding="utf-8")
ICI = os.path.dirname(os.path.abspath(__file__))
EXE = os.path.join(ICI, "..", "target", sys.argv[1] if len(sys.argv) > 1 else "release", "canape.exe")
IMG = os.path.join(ICI, "..", "tmp", "interface"); os.makedirs(IMG, exist_ok=True)
rates = []
UI2 = sys.argv[2] if len(sys.argv) > 2 else None


def verifie(nom, ok, d=""):
    print(("OK    " if ok else "RATE  ") + nom + (f"   [{d}]" if d != "" else ""), flush=True)
    if not ok: rates.append(nom)


def appli(*a):
    p = subprocess.Popen([EXE, "--sans-fenetre", "--local", *a], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    return p, p.stdout.readline().strip()


async def page(pw, nom, url, taille, coeurs=None, frein=1, args=()):
    b = await pw.chromium.launch(channel="chrome", args=["--autoplay-policy=no-user-gesture-required", *(["--disable-features=LocalNetworkAccessChecks,LocalNetworkAccessChecksWebSockets,BlockInsecurePrivateNetworkRequests"] if UI2 else []), *args])
    p = await (await b.new_context(viewport=taille)).new_page()
    p.erreurs = []
    p.on("pageerror", lambda e: p.erreurs.append(str(e)))
    p.on("console", lambda m: m.type == "error" and p.erreurs.append(m.text))
    if coeurs:  # tout ce Chrome sur quelques coeurs seulement
        for x in psutil.process_iter(["name", "ppid", "cmdline"]):
            if x.info["name"] == "chrome.exe" and "playwright" in " ".join(x.info["cmdline"] or []) and x.pid not in deja:
                try: x.cpu_affinity(coeurs)
                except psutil.Error: pass
    for x in psutil.process_iter(["name"]):
        if x.info["name"] == "chrome.exe": deja.add(x.pid)
    if UI2:  # essaie une autre interface sans recompiler
        for f in ("app.js", "style.css"):
            await p.route("**/" + f, (lambda f: lambda r: r.fulfill(path=os.path.join(UI2, f)))(f))
        await p.route(url, lambda r: r.fulfill(path=os.path.join(UI2, "index.html"), content_type="text/html"))
    await p.goto(url)
    if frein > 1:
        await (await p.context.new_cdp_session(p)).send("Emulation.setCPUThrottlingRate", {"rate": frein})
    p.nom = nom
    return b, p

async def attend(p, js, delai=9):
    for _ in range(int(delai * 20)):
        if await p.evaluate(js): return True
        await asyncio.sleep(.05)
    return False

deja = {x.pid for x in psutil.process_iter(["name"]) if x.info["name"] == "chrome.exe"}


async def main():
    ps = [appli("--mire"), appli(), appli()]
    async with async_playwright() as pw:
        bs = []
        try:
            b, h = await page(pw, "hote", ps[0][1], dict(width=1120, height=860)); bs.append(b)
            await h.click("#creer")
            verifie("canape cree", await attend(h, "document.getElementById('code').textContent.length===8"))
            await h.wait_for_timeout(900)
            await h.screenshot(path=f"{IMG}/hote_vide.png")
            await h.click("#copy", trial=True)
            inv = await h.evaluate("info.invitation")
            G = []
            for (nom, t, c, f, a), (_, url) in zip([("BonPC", dict(width=2560, height=1440), None, 1, ()),
                                                   ("PetitPC", dict(width=1366, height=768), [0, 1], 4, ("--disable-gpu",))], ps[1:]):
                b, g = await page(pw, nom, url, t, c, f, a); bs.append(b); G.append(g)
                await g.fill("#n", nom); await g.fill("#c", inv); await g.click("#go")
                verifie(f"{nom} installe", await attend(g, "document.body.classList.contains('in-room')"))
            await h.click("#screen")
            for g in G:
                verifie(f"{g.nom} a l'image", await attend(g, "document.body.classList.contains('live')"))
            for i in range(6):
                await asyncio.sleep(3)
                for g in G:
                    print("  ", g.nom, await g.evaluate("[$('s').textContent,stat.codec,'decode '+stat.decode_ms,'retard '+stat.retard_ms,'pannes '+stat.M.pannes+' reprises '+stat.M.reprises,document.body.className]"), flush=True)
            for g in G:
                f, r = await g.evaluate("[stat.fps,stat.retard_ms]")
                verifie(f"{g.nom} : jouable", f >= (55 if g.nom == "BonPC" else 25) and 0 < r < 120, f"{f} fps, {r} ms de decodage + affichage")
                await g.screenshot(path=f"{IMG}/{g.nom}.png")
            await h.screenshot(path=f"{IMG}/hote_plein.png")
            for p in [h, *G]:
                verifie(f"{p.nom} : aucune erreur", not p.erreurs, p.erreurs[:3] or "")
        finally:
            for b in bs: await b.close()
            for p, _ in ps:
                p.stdin.close()
                try: p.wait(5)
                except subprocess.TimeoutExpired: p.kill()
    print("rates :", rates)


asyncio.run(main())
