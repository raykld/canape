"""Les invites par le navigateur, sur le meme flux que ceux de l'appli. L'hote partage la mire.
usage : py -3 web.py [release|debug] [--tunnel]   (--tunnel : un vrai lien Cloudflare, donc internet)"""
import asyncio, os, sys
TUNNEL = "--tunnel" in sys.argv
sys.argv = [a for a in sys.argv if a != "--tunnel"]
ICI = os.path.dirname(os.path.abspath(__file__))
exec(open(os.path.join(ICI, "bout.py"), encoding="utf-8").read().split("\nasync def main()")[0])
from playwright.async_api import async_playwright

FAUSSE = """window.pad={id:'x',index:0,connected:true,mapping:'standard',axes:[0,0,0,0],buttons:Array.from({length:17},()=>({pressed:false,value:0})),
 vibrationActuator:{playEffect:(t,o)=>{window.vibre=o;return Promise.resolve()},reset:()=>Promise.resolve()}};navigator.getGamepads=()=>window.avecPad?[window.pad]:[];
 window.appuie=(i,on)=>{window.avecPad=true;window.pad.buttons[i]={pressed:on,value:+on}}"""


class Hote(Appli):
    """Le vrai mode internet, mais avec un carnet jetable."""
    async def __aenter__(self):
        if TUNNEL:
            os.environ["CANAPE_DOSSIER"] = os.path.join(ICI, "..", "tmp", "web")
            vrai, subprocess.Popen = subprocess.Popen, lambda a, **k: vrai([x for x in a if x != "--local"], **k)
            try:
                return await super().__aenter__()
            finally:
                subprocess.Popen = vrai
        return await super().__aenter__()


async def jusque(f, d=10):
    fin = time.perf_counter() + d
    while time.perf_counter() < fin:
        if r := await f():
            return r
        await asyncio.sleep(.05)


async def main():
    async with Hote("hote", "--mire") as h, async_playwright() as pw:
        nav = await pw.chromium.launch(channel="chrome", args=["--allow-loopback-in-peer-connection", "--autoplay-policy=no-user-gesture-required", "--mute-audio"])
        await h.dit("creer")
        info = await h.attend("hote", delai=15)
        t = time.perf_counter()
        await h.dit("web", on=True)
        w = await h.attend("web", lambda m: m["etat"] != "cours", delai=40)
        verifie("lien web cree", w and w["etat"] == "pret" and w["lien"].endswith("#" + info["code"]), "%.1f s %s" % (time.perf_counter() - t, (w or {}).get("texte", "")))
        lien = w["lien"]
        base = lien.split("#")[0]
        hote = base.split("/")[2]

        # --- ce que le lien ne doit pas ouvrir
        for chemin in ("ws", h.url.split("/")[3] + "/", h.url.split("/")[3] + "/ws", "host", "../"):
            async with h.s.get(base + chemin) as r:
                corps = await r.text()
                verifie("rien d'autre que la page : /" + chemin, r.status == 404 or chemin == "../" and "web.js" in corps, r.status)
        origine = base.rstrip("/")
        async with h.s.post(base + "offre", data="{}", headers={"Origin": "https://evil.com"}) as r:
            verifie("offre refusee depuis un autre site", r.status == 403, r.status)
        if not TUNNEL:
            async with h.s.get(base, headers={"Host": "evil.com"}) as r:
                verifie("offre refusee avec un autre Host", r.status == 403, r.status)
            async with h.s.post(base + "offre", data="x" * 70000, headers={"Origin": origine}) as r:
                verifie("offre geante refusee", r.status == 413, r.status)

        await h.dit("ecran", on=True)
        async with Appli("appli") as a:
            if not TUNNEL:
                await a.dit("rejoindre", invitation=info["invitation"], nom="Appli")
                await a.attend("entre")
                await a.dit("want", res=1080, codecs=[1])
            pages = []
            for i in range(2):
                c = await nav.new_context(viewport={"width": 1920, "height": 1080})
                p = await c.new_page()
                p.fautes = []
                p.on("pageerror", lambda e, p=p: p.fautes.append(str(e)))
                p.on("console", lambda m, p=p: m.type in ("error", "warning") and p.fautes.append(m.text))
                await p.add_init_script(FAUSSE)
                await p.goto(lien)
                await jusque(lambda: p.evaluate("document.getElementById('c').value.length===8"))
                await p.fill("#n", "Web%d" % (i + 1))
                if i == 0:
                    await p.screenshot(path=os.path.join(ICI, "..", "tmp", "web-accueil.png"))
                t = time.perf_counter()
                await p.click("#go")
                ok = await jusque(lambda: p.evaluate("document.body.classList.contains('live')"), 15)
                verifie(f"Web{i+1} voit l'image", ok, "%.0f ms, %s" % ((time.perf_counter() - t) * 1000, await p.evaluate("document.getElementById('msg').textContent+'|'+document.body.className")))
                pages.append(p)
            ids = {m["nom"]: m["id"] for m in h.msgs if m["type"] == "viewer"}
            print("   ", ids)
            await asyncio.sleep(12)
            n0 = len(h.msgs)
            avant = [await p.evaluate("canapeWeb().ecran.getVideoPlaybackQuality().totalVideoFrames") for p in pages]
            g = await mesure([a], 5) if not TUNNEL else None
            if TUNNEL:
                await asyncio.sleep(5)
            for i, p in enumerate(pages):
                n = await p.evaluate("canapeWeb().ecran.getVideoPlaybackQuality().totalVideoFrames") - avant[i]
                s = await p.evaluate("""async()=>{let r={};(await canapeWeb().pc.getStats()).forEach(x=>{if(x.type==='inbound-rtp'&&x.kind==='video')r={h:x.frameHeight,dec:x.decoderImplementation,drop:x.framesDropped,gel:x.freezeCount,
                 tampon:+(x.jitterBufferDelay/x.jitterBufferEmittedCount*1000).toFixed(1),decode:+(x.totalDecodeTime/x.framesDecoded*1000).toFixed(1),cles:x.keyFramesDecoded,pertes:x.packetsLost,nack:x.nackCount};if(x.type==='candidate-pair'&&x.nominated)r.rtt=x.currentRoundTripTime*1000});return{...r,ret:window.stat.retard_ms,txt:document.getElementById('s').textContent}}""")
                verifie(f"Web{i+1} fluide", n / 5 > 50, f"{n/5:.0f} images/s {s}")
            if g:
                verifie("et l'appli aussi", g[0]["fps"] > 55, g[0])
            vus = {m["id"]: m for m in h.msgs[n0:] if m["type"] == "viewer-info"}
            print("    chez l'hote :", [(k, v["h"], v["fps"], round(v["mbps"], 1), v["rtt"], v["sature"]) for k, v in vus.items()])
            p, q = pages
            await p.screenshot(path=os.path.join(ICI, "..", "tmp", "web-image.png"))

            # --- manette
            depart = xinput()
            await p.evaluate("appuie(0,true)")
            ok = await jusque(lambda: asyncio.sleep(0, [x for x in xinput().values() if x[0] == 0x1000]), 8)
            verifie("la manette du navigateur arrive au jeu", ok, xinput())
            await p.evaluate("appuie(0,false)")
            verifie("et se relache", await jusque(lambda: asyncio.sleep(0, xinput() and all(x[0] == 0 for x in xinput().values()))), xinput())
            vus = 0
            for _ in range(20):
                await p.evaluate("appuie(1,true);setTimeout(()=>appuie(1,false),8)")
                f = time.perf_counter() + .15
                haut = False
                while time.perf_counter() < f:
                    haut |= any(x[0] == 0x2000 for x in xinput().values())
                    await asyncio.sleep(.002)
                vus += haut
            verifie("appuis tres brefs", vus == 20, f"{vus}/20")

            class V(ctypes.Structure):
                _fields_ = [("g", ctypes.c_ushort), ("p", ctypes.c_ushort)]
            for i in xinput():
                ctypes.windll.xinput1_4.XInputSetState(i, ctypes.byref(V(65535, 0)))
            verifie("la vibration revient au navigateur", await jusque(lambda: p.evaluate("window.vibre?.strongMagnitude===1")))
            for i in xinput():
                ctypes.windll.xinput1_4.XInputSetState(i, ctypes.byref(V(0, 0)))

            # --- clavier : bloque par defaut, autorise, puis recoupe
            verifie("clavier bloque par defaut", await p.evaluate("document.getElementById('k').disabled"))
            await h.dit("kbm", id=ids["Web1"], on=True)
            verifie("clavier autorise", await jusque(lambda: p.evaluate("!document.getElementById('k').disabled")))
            await h.dit("kbm", id=ids["Web1"], on=False)
            verifie("clavier recoupe", await jusque(lambda: p.evaluate("document.getElementById('k').disabled")))

            # --- qualite a la demande, coupure et reprise
            await p.select_option("#qs", "720")
            verifie("720p a la demande", await jusque(lambda: p.evaluate("canapeWeb().ecran.videoHeight===720")))
            await p.select_option("#qs", "1440")
            verifie("1440p a la demande", await jusque(lambda: p.evaluate("canapeWeb().ecran.videoHeight===1440"), 15))
            await h.dit("ecran", on=False)
            verifie("coupure de l'ecran", await jusque(lambda: p.evaluate("!document.body.classList.contains('live')")))
            await h.dit("ecran", on=True)
            verifie("reprise de l'ecran", await jusque(lambda: p.evaluate("document.body.classList.contains('live')")))

            # --- reglages
            n = len(a.msgs)
            await h.dit("regles", v={"places": 2, "debit": 10, "ps4": True, "amis_seuls": False, "inactif": 0, "son": 128, "h264": False})
            verifie("personne n'est mis dehors par un reglage", not await a.attend("coupe", depuis=n, delai=1))
            await asyncio.sleep(3)
            verifie("la manette est devenue PlayStation", not [i for i in xinput() if i not in depart], xinput())
            await h.dit("regles", v={})

            # --- departs
            n = len(h.msgs)
            await q.close()
            verifie("onglet ferme : sa place se libere", await h.attend("viewer-left", lambda m: m["id"] == ids["Web2"], depuis=n))
            await h.dit("virer", id=ids["Web1"])
            verifie("vire par l'hote", await jusque(lambda: p.evaluate("document.getElementById('msg').textContent.includes('retiré')")), await p.evaluate("document.getElementById('msg').textContent"))
            # --- mauvais codes
            await p.evaluate("document.getElementById('c').value='AAAAAAAA'")
            await p.click("#go")
            verifie("mauvais code refuse", await jusque(lambda: p.evaluate("document.getElementById('msg').textContent==='Mauvais code.'")))
            if not TUNNEL:
                codes = []
                for _ in range(6):
                    async with h.s.post(base + "offre", json={"code": "BBBBBBBB", "nom": "x", "sdp": ""}, headers={"Origin": origine}) as r:
                        codes.append((await r.json())["texte"])
                verifie("bloque apres 5 essais", "attends" in codes[-1], codes[-1])
            print("    fautes :", p.fautes[:6])
            await h.dit("web", on=False)
            await asyncio.sleep(.5)
            try:
                async with h.s.get(base) as r:
                    verifie("lien ferme", r.status != 200, r.status)
            except aiohttp.ClientError:
                verifie("lien ferme", True)
        await nav.close()
    print("\n%d verifications, %d ratees : %s" % (len(bilan), sum(not o for _, o in bilan), [n for n, o in bilan if not o]))


asyncio.run(main())
