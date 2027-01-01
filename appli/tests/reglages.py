"""L'ecran des reglages de l'hote, dans Chrome, et ce qu'ils changent vraiment. usage : py -3 reglages.py [release|debug]"""
import asyncio, os, sys
ICI = os.path.dirname(os.path.abspath(__file__))
exec(open(os.path.join(ICI, "bout.py"), encoding="utf-8").read().split("\nasync def main()")[0])
from playwright.async_api import async_playwright


class Page(Appli):
    """L'appli seule : c'est Chrome qui ouvre son interface."""
    async def __aenter__(self):
        self.p = subprocess.Popen([EXE, "--sans-fenetre", "--local", *self.args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
                                  env={**os.environ, "CANAPE_DOSSIER": os.path.join(ICI, "..", "tmp", "reglages")})
        self.url = (await asyncio.to_thread(self.p.stdout.readline)).strip()
        return self

    async def __aexit__(self, *_):
        self.p.stdin.close()
        await asyncio.to_thread(self.p.wait, 6)


async def jusque(f, d=8):
    fin = time.perf_counter() + d
    while time.perf_counter() < fin:
        if r := await f():
            return r
        await asyncio.sleep(.05)


async def main():
    async with async_playwright() as pw:
        nav = await pw.chromium.launch(channel="chrome", args=["--mute-audio"])
        for tour in range(2):
            async with Page("hote", "--mire") as h:
                p = await nav.new_page(viewport={"width": 1120, "height": 860})
                fautes = []
                p.on("pageerror", lambda e: fautes.append(str(e)))
                await p.goto(h.url)
                await p.fill("#n", "Testeur")
                await p.click("#creer")
                await jusque(lambda: p.evaluate("document.body.classList.contains('hote')"))
                lit = lambda: p.evaluate("Object.fromEntries([...document.querySelectorAll('#regl select')].map(s=>[s.name,s.value]))")
                await asyncio.sleep(1)
                if tour == 1:
                    verifie("les reglages sont gardes", (await lit()) == {"debit": "20", "ps4": "true", "places": "1", "amis_seuls": "false", "inactif": "30", "son": "256", "h264": "true"}, await lit())
                    for s, v in (("debit", "0"), ("ps4", "false"), ("places", "4"), ("inactif", "0"), ("son", "128"), ("h264", "false")):
                        await p.select_option(f"#regl select[name={s}]", v, force=True)
                    await p.close()
                    continue
                await p.screenshot(path=os.path.join(ICI, "..", "tmp", "reglages-canape.png"))
                await p.click("#bregl")
                await asyncio.sleep(.4)
                for s, v in (("debit", "20"), ("ps4", "true"), ("places", "1"), ("inactif", "30"), ("son", "256"), ("h264", "true")):
                    await p.select_option(f"#regl select[name={s}]", v)
                await p.screenshot(path=os.path.join(ICI, "..", "tmp", "reglages.png"))
                inv = await p.evaluate("info.invitation")
                await p.keyboard.press("Escape")
                async with Appli("a") as a, Appli("b") as b:
                    await p.click("#screen")
                    await a.dit("rejoindre", invitation=inv, nom="A")
                    verifie("le premier entre", await a.attend("entre"))
                    await a.dit("want", res=1080, codecs=[3, 2, 1])
                    await b.dit("rejoindre", invitation=inv, nom="B")
                    r = await b.attend("coupe", delai=5) or await b.attend("refus", delai=1)
                    verifie("une seule place", r and "1 max" in r["texte"], r)
                    await asyncio.sleep(2)
                    verifie("H264 seulement", a.video and a.video[-1][2] == 1)
                    await p.click("#bregl")
                    await p.select_option("#regl select[name=h264]", "false")
                    await asyncio.sleep(2)
                    verifie("puis le meilleur format", a.video[-1][2] == 3, a.video[-1][2])
                    await p.select_option("#regl select[name=h264]", "true")
                    await p.select_option("#regl select[name=places]", "4")
                    await p.select_option("#regl select[name=amis_seuls]", "true")
                    n = len(b.msgs)
                    await b.dit("rejoindre", invitation=inv, nom="B")
                    r = await b.attend("refus", depuis=n)
                    verifie("reserve aux potes enregistres", r and "enregistr" in r["texte"], r)
                    await p.select_option("#regl select[name=amis_seuls]", "false")
                    n = len(b.msgs)
                    await b.dit("rejoindre", invitation=inv, nom="B")
                    verifie("et rouvert a tous", await b.attend("entre", depuis=n))
                    await p.select_option("#regl select[name=places]", "1")
                    await asyncio.sleep(.3)
                    await p.keyboard.press("Escape")
                    await asyncio.sleep(1)
                    await p.screenshot(path=os.path.join(ICI, "..", "tmp", "reglages-potes.png"))
                verifie("aucune erreur dans la page", not fautes, fautes)
                await p.close()
        await nav.close()
    print("\n%d verifications, %d ratees : %s" % (len(bilan), sum(not o for _, o in bilan), [n for n, o in bilan if not o]))


asyncio.run(main())
