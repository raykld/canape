"""La vraie fenetre d'un invite (une petite fenetre s'ouvre) : canape retenu, mise a jour, et l'appli qui se rouvre seule.
Captures dans tmp/potes. usage : py -3 fenetre.py"""
import asyncio, os, shutil, subprocess, sys
import psutil
sys.argv = ["interface.py"]
ICI = os.path.dirname(os.path.abspath(__file__))
exec(compile(open(os.path.join(ICI, "interface.py"), encoding="utf-8").read().replace("asyncio.run(main())", ""), "interface.py", "exec"))
T = os.path.join(ICI, "..", "tmp", "fenetre"); shutil.rmtree(T, ignore_errors=True)
CLE, SIGNE = os.path.join(os.path.expanduser("~"), ".canape-signature", "cle"), os.path.join(ICI, "..", "target", "debug", "examples", "signe.exe")
def dossier(n, v):
    d = os.path.join(T, n); os.makedirs(d); f = os.path.join(d, "Canape.exe")
    subprocess.run([SIGNE, CLE, EXE, v, f], check=True, stdout=subprocess.DEVNULL)
    return f, {**os.environ, "CANAPE_DOSSIER": d, "LOCALAPPDATA": d, "CANAPE_ECOUTE": "127.0.0.1", "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": "--remote-debugging-port=9333"}
async def cdp(pw):
    for _ in range(80):
        try:
            b = await pw.chromium.connect_over_cdp("http://127.0.0.1:9333"); p = b.contexts[0].pages[0]
            if await p.evaluate("document.querySelector('#ver')?.textContent||''"): return p
        except Exception: pass
        await asyncio.sleep(.25)
async def m():
    fh, eh = dossier("hote", "0.2.1"); fi, ei = dossier("invite", "0.2.0")
    h = subprocess.Popen([fh, "--sans-fenetre", "--mire", "--local"], env=eh, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8"); url = h.stdout.readline().strip()
    vieux = subprocess.Popen([fi, "--local"], env=ei)
    try:
        async with async_playwright() as pw:
            _, H = await page(pw, "hote", url, dict(width=1120, height=860)); H.set_default_timeout(8000)
            await attend(H, "document.querySelector('#ver').textContent!=''"); await H.fill("#n", "Max"); await H.click("#creer"); await attend(H, "document.body.classList.contains('hote')")
            inv = await H.evaluate("info.invitation"); await H.click("#screen")
            I = await cdp(pw); verifie("la fenetre de l'invite s'ouvre", I, await I.evaluate("$('ver').textContent"))
            await I.fill("#n", "Lina"); await I.fill("#c", inv); await I.click("#go")
            verifie("bandeau de mise a jour", await attend(I, "!$('maj').hidden"), await I.evaluate("$('maj').textContent"))
            await attend(H, "V.size==1"); b = H.locator(".seat.in .ami:visible"); await b.click()
            verifie("bouton Enregistrer", await attend(H, "document.querySelector('.ami.oui')?.textContent=='Enregistré'"))
            await asyncio.sleep(1.2); await H.screenshot(path=os.path.join(T, "hote.png")); await I.screenshot(path=os.path.join(T, "invite.png"))
            await H.click("#bamis"); await asyncio.sleep(.3); await H.screenshot(path=os.path.join(T, "amis.png")); await H.keyboard.press("Escape")
            await I.click("#maj .btn.go"); await asyncio.sleep(6); await I.screenshot(path=os.path.join(T, "cours.png"))
            for _ in range(240):
                if vieux.poll() is not None: break
                await asyncio.sleep(.25)
            verifie("l'ancienne fenetre se ferme", vieux.poll() is not None)
            I = await cdp(pw); v = I and await I.evaluate("$('ver').textContent")
            verifie("la nouvelle s'ouvre toute seule", v == "v0.2.1", v)
            verifie("un seul Canape chez l'invite", sum(x.info["exe"] == os.path.realpath(fi) for x in psutil.process_iter(["exe"])) == 1)
            verifie("le canape de Max est propose", await attend(I, "$('mes').textContent.includes('Chez Max')"), await I.evaluate("$('msg').textContent"))
            await asyncio.sleep(1); await I.screenshot(path=os.path.join(T, "accueil.png"))
            await I.click("#mes .btn"); verifie("un clic et on est revenu", await attend(I, "document.body.classList.contains('live')", 12), await I.evaluate("[$('msg').textContent,document.body.className,document.hidden,JSON.stringify(window.stat.M),$('mes').textContent].join(' | ')"))
            await asyncio.sleep(1); verifie("pas d'erreur", not H.erreurs, H.erreurs[:3])
    finally:
        for x in psutil.process_iter(["exe"]):
            if x.info["exe"] and os.path.dirname(x.info["exe"]) == os.path.realpath(os.path.join(T, "invite")): x.terminate()
        h.stdin.close(); h.wait(8)
    print("rates :", rates)
asyncio.run(m())
