"""Test de bout en bout SANS interface : de vraies copies de Canape.exe, pilotees par leur WebSocket local.
L'hote partage la mire (jamais le vrai ecran). usage : py -3 bout.py [release|debug] [secondes]"""
import asyncio, ctypes, json, os, struct, subprocess, sys, time
import aiohttp

sys.stdout.reconfigure(encoding='utf-8')

ICI = os.path.dirname(os.path.abspath(__file__))
MODE = sys.argv[1] if len(sys.argv) > 1 else "release"
DUREE = float(sys.argv[2]) if len(sys.argv) > 2 else 6
EXE = os.path.join(ICI, "..", "target", MODE, "canape.exe")
bilan = []


def verifie(nom, ok, detail=""):
    bilan.append((nom, bool(ok)))
    print(("OK    " if ok else "RATE  ") + nom + (f"   [{detail}]" if detail != "" else ""), flush=True)


class XState(ctypes.Structure):
    _fields_ = [("n", ctypes.c_uint), ("b", ctypes.c_ushort), ("lt", ctypes.c_ubyte), ("rt", ctypes.c_ubyte), ("a", ctypes.c_short * 4)]


def xinput():
    r = {}
    for i in range(4):
        s = XState()
        if ctypes.windll.xinput1_4.XInputGetState(i, ctypes.byref(s)) == 0:
            r[i] = (s.b, s.lt, s.rt, tuple(s.a))
    return r


class Appli:
    """Une copie de l'appli, et son interface imitee."""
    def __init__(self, nom, *args):
        self.nom, self.args = nom, args
        self.msgs, self.video, self.son, self.apercus = [], [], [], 0
        self.neuf = asyncio.Event()

    async def __aenter__(self):
        self.p = subprocess.Popen([EXE, "--sans-fenetre", "--local", *self.args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        self.url = (await asyncio.to_thread(self.p.stdout.readline)).strip()
        self.base = "/".join(self.url.split("/")[:3])
        self.s = aiohttp.ClientSession()
        self.ws = await self.s.ws_connect(self.url.replace("http", "ws", 1) + "ws", headers={"Origin": self.base}, max_msg_size=0)
        self.t = asyncio.create_task(self.lit())
        await self.attend("accueil")
        return self

    async def __aexit__(self, *_):
        self.t.cancel()
        await self.s.close()
        try:
            self.p.stdin.close()
            await asyncio.to_thread(self.p.wait, 6)
        except Exception:
            print("   (arret force de", self.nom, ")")
            self.p.kill()

    async def lit(self):
        async for m in self.ws:
            t = time.perf_counter()
            if m.type == aiohttp.WSMsgType.BINARY:
                g = m.data[0]
                if g == 1:
                    _, dr, codec, _, w, h, seq, flux, pts = struct.unpack_from("<BBBBHHIIQ", m.data)
                    self.video.append((t, dr & 1, codec, w, h, seq, flux, pts, len(m.data) - 24))
                elif g == 2:
                    self.son.append((t, *struct.unpack_from("<IQ", m.data, 4), len(m.data) - 16))
                elif g == 3:
                    self.apercus += 1
            elif m.type == aiohttp.WSMsgType.TEXT:
                self.msgs.append(json.loads(m.data))
            self.neuf.set()

    async def dit(self, type, **k):
        await self.ws.send_str(json.dumps({"type": type, **k}))

    async def attend(self, type, test=lambda m: True, delai=8, depuis=0):
        fin = time.perf_counter() + delai
        while True:
            for m in self.msgs[depuis:]:
                if m["type"] == type and test(m):
                    return m
            reste = fin - time.perf_counter()
            if reste <= 0:
                return None
            self.neuf.clear()
            try:
                await asyncio.wait_for(self.neuf.wait(), min(reste, .25))
            except asyncio.TimeoutError:
                pass

    async def manette(self, b=0, l=(0, 0), a=(0, 0, 0, 0)):
        await self.dit("input", e={"t": "g", "b": b, "l": list(l), "a": list(a)})


def coherent(v):
    """Chaque flux commence par une image cle, et les numeros se suivent ; un trou n'est permis que devant une cle."""
    vus, trous = {}, 0
    for _, cle, codec, w, h, seq, flux, pts, n in v:
        if flux not in vus:
            if not cle:
                return False, "flux %d commence sans image cle" % flux
        elif seq != vus[flux] + 1:
            trous += 1
            if not cle:
                return False, "trou %d -> %d sans image cle" % (vus[flux], seq)
        vus[flux] = seq
    return True, "%d images, %d flux, %d sauts" % (len(v), len(vus), trous)


def debit(v, d):
    return sum(x[8] for x in v) * 8 / d / 1e6


async def mesure(gs, d):
    for g in gs:
        g.debut = len(g.video)
    await asyncio.sleep(d)
    r = []
    for g in gs:
        v = g.video[g.debut:]
        ecarts = sorted((b[0] - a[0]) * 1000 for a, b in zip(v, v[1:])) or [0]
        r.append(dict(nom=g.nom, fps=round(len(v) / d, 1), h=v[-1][4] if v else 0, codec=v[-1][2] if v else 0, mbps=round(debit(v, d), 1),
                      ecart_p99=round(ecarts[int(len(ecarts) * .99) - 1], 1), latence=round(sorted(x[0] * 1e6 - x[7] for x in v)[len(v) // 2] / 1000, 1) if v else None))
    return r


async def main():
    depart = xinput()
    async with Appli("hote", "--mire") as h:
        # --- le serveur local ne parle qu'a sa propre page
        s = h.s
        for nom, url, tete in (("sans jeton", h.base + "/", {}), ("mauvais jeton", h.base + "/" + "0" * 32 + "/", {}), ("mauvais Host", h.url, {"Host": "evil.com"})):
            async with s.get(url, headers=tete) as r:
                verifie(f"page refusee : {nom}", r.status in (403, 404), r.status)
        for o in ("http://evil.com", "null", None):
            try:
                w = await s.ws_connect(h.url.replace("http", "ws", 1) + "ws", headers={"Origin": o} if o else {})
                await w.close()
                verifie(f"WebSocket refuse : Origin {o}", False)
            except aiohttp.WSServerHandshakeError as e:
                verifie(f"WebSocket refuse : Origin {o}", e.status == 403, e.status)

        await h.dit("creer")
        info = await h.attend("hote")
        verifie("canape cree", info and len(info["code"]) == 8, {k: info[k] for k in ("code", "codecs", "manettes")} if info else None)
        inv = info["invitation"]
        print("   invitation :", len(inv), "caracteres ;", len(info["ecrans"]), "ecran(s) ;", len(info["apps"]), "programme(s) avec du son")

        noms = ["Pote1", "Pote2", "pote1", "<b>Pote4</b>"]
        async with Appli("Pote1") as a, Appli("Pote2") as b, Appli("Pote3") as c, Appli("Pote4") as d, Appli("Trop") as x:
            G = [a, b, c, d]
            t = time.perf_counter()
            for g, n in zip(G, noms):
                await g.dit("rejoindre", invitation=f"yo viens \n {inv} \n vite", nom=n)
                e = await g.attend("entre")
                verifie(f"{g.nom} est entre", e, e and e["nom"])
                await g.dit("want", res=1080, codecs=[1])
            print("   4 arrivees en %.1f s" % (time.perf_counter() - t))
            r = await a.attend("roster", lambda m: len(m["list"]) == 4)
            verifie("tout le monde a une place", r and sorted(p["place"] for p in r["list"]) == [0, 1, 3, 4], r and [(p["nom"], p["place"]) for p in r["list"]])
            verifie("pas d'image avant le partage", (await a.attend("status")) and not a.video)
            await x.dit("rejoindre", invitation=inv, nom="Trop")
            e = await x.attend("refus")
            verifie("5e invite refuse", e, e and e["texte"])

            # --- image
            t = time.perf_counter()
            await h.dit("ecran", on=True)
            verifie("partage lance", await h.attend("ecran", lambda m: m["on"]))
            while not all(g.video for g in G) and time.perf_counter() - t < 8:
                await asyncio.sleep(.01)
            verifie("tout le monde a l'image", all(g.video for g in G), "%.0f ms" % ((time.perf_counter() - t) * 1000))
            await asyncio.sleep(1.5)
            for m in await mesure(G, DUREE):
                verifie(f"{m['nom']} : 1080p60 en H264", m["h"] == 1080 and m["codec"] == 1 and m["fps"] > 56, m)
            verifie("apercu de l'hote", h.apercus > 5, h.apercus)

            # --- chacun sa qualite et son codec, en marche
            await a.dit("want", res=1440, codecs=[3, 2, 1]); await b.dit("want", res=1440, codecs=[2, 1]); await c.dit("want", res=720, codecs=[1])
            await asyncio.sleep(2)
            for m, (hh, co) in zip(await mesure(G, DUREE), ((1440, info["codecs"] and (3 if 3 in info["codecs"] else 2)), (1440, 2), (720, 1), (1080, 1))):
                verifie(f"{m['nom']} : {hh}p, codec {co}, avec 4 qualites a la fois", m["h"] == hh and m["codec"] == co and m["fps"] > 56, m)
            await h.dit("max", res=1080); await asyncio.sleep(1.5)
            verifie("limite de l'hote a 1080p", a.video[-1][4] == 1080 and c.video[-1][4] == 720, [g.video[-1][4] for g in G])
            await h.dit("max", res=1440); await h.dit("fps", v=30); await asyncio.sleep(1.5)
            m = (await mesure([a], 2))[0]
            verifie("passage a 30 images/s", 27 < m["fps"] < 33, m)
            await h.dit("fps", v=60); await asyncio.sleep(.5)
            for g in G:
                verifie(f"{g.nom} : flux coherent", *coherent(g.video))
            n = sum(x[1] for x in a.video)
            await a.dit("image_cle"); await asyncio.sleep(.6)
            verifie("image cle a la demande", sum(x[1] for x in a.video) > n)

            # --- manettes
            for i, g in enumerate(G):
                await g.manette(1 << i, (i / 4, 1), (.5, -1, 0, .25))
            await asyncio.sleep(3)
            p = {k: v for k, v in xinput().items() if k not in depart}
            libres = 4 - len(depart)
            verifie("manettes vues par Windows", len(p) == min(4, libres) and {v[0] for v in p.values()} <= {0x1000, 0x2000, 0x4000, 0x8000} and
                    all(v[2] == 255 and abs(v[3][0] - 16384) < 3 and v[3][1] == 32767 for v in p.values()), p)
            g0 = [len(g.msgs) for g in G]
            ctypes.windll.xinput1_4.XInputSetState(0, ctypes.byref((ctypes.c_ushort * 2)(65535, 0)))
            await asyncio.sleep(.4)
            vib = [[(m["g"], m["p"]) for m in g.msgs[n:] if m["type"] == "vibre"] for g, n in zip(G, g0)]
            ctypes.windll.xinput1_4.XInputSetState(0, ctypes.byref((ctypes.c_ushort * 2)(0, 0)))
            verifie("vibration du jeu chez un seul invite", sorted(map(len, vib)) == [0, 0, 0, 1] and (255, 0) in sum(vib, []), vib)
            # appui tres bref : doit etre vu par le jeu
            vu, fin = False, time.perf_counter() + .5
            await a.manette(0); await asyncio.sleep(.1)
            await a.manette(1 << 9); await a.manette(0)
            while time.perf_counter() < fin:
                vu |= any(v[0] == 0x10 for v in xinput().values())
                await asyncio.sleep(0)
            verifie("appui tres bref vu par le jeu", vu)
            await a.dit("input", e={"t": "gx"}); await asyncio.sleep(1)
            verifie("manette debranchee", len(xinput()) == len(depart) + min(4, libres) - 1, xinput().keys())

            # --- clavier : bloque puis autorise
            shift = lambda: bool(ctypes.windll.user32.GetAsyncKeyState(0xA1) & 0x8000)
            touche = lambda d: a.dit("input", e={"t": "k", "c": "ShiftRight", "d": d})
            ida = next(p["id"] for p in r["list"] if p["place"] == 1)
            await touche(1); await asyncio.sleep(.2)
            verifie("clavier bloque par defaut", not shift()); await touche(0)
            await h.dit("kbm", id=ida, on=True)
            verifie("invite prevenu", await a.attend("kbm", lambda m: m["on"]))
            await touche(1); await asyncio.sleep(.2); vu = shift()
            await h.dit("kbm", id=ida, on=False); await asyncio.sleep(.2)
            verifie("clavier autorise, puis relache quand on retire le droit", vu and not shift(), (vu, shift()))

            # --- infos hote
            i = await h.attend("viewer-info", lambda m: m["id"] == ida and m["fps"] > 50, depuis=len(h.msgs) - 40)
            verifie("infos de l'invite chez l'hote", i, i)

            # --- coupure et reprise
            await h.dit("ecran", on=False)
            verifie("coupure annoncee", await a.attend("status", lambda m: "plus" in m["texte"]))
            for g in G: g.video.clear()
            await asyncio.sleep(.5); await h.dit("ecran", on=True); await asyncio.sleep(1.5)
            verifie("reprise", all(g.video and g.video[0][1] for g in G), [len(g.video) for g in G])

            # --- departs
            n = len(h.msgs)
            await b.dit("quitter")
            verifie("depart vu tout de suite", await h.attend("viewer-left", delai=1.5, depuis=n))
            idc = next(p["id"] for p in r["list"] if p["nom"].startswith("pote1"))
            await h.dit("virer", id=idc)
            e = await c.attend("coupe", delai=2)
            verifie("invite vire", e, e and e["texte"])
            await x.dit("rejoindre", invitation=inv, nom="Enfin")
            verifie("la place liberee ressert", await x.attend("entre"))
            n = len(h.msgs)
            d.p.kill()
            verifie("depart brutal vu", await h.attend("viewer-left", delai=9, depuis=n))

            # --- fermeture de l'hote
            t = time.perf_counter()
            await h.dit("quitter")
            e = await a.attend("coupe", delai=8)
            verifie("invites prevenus quand l'hote ferme", e, e and "%s (%.1f s)" % (e["texte"], time.perf_counter() - t))
            await asyncio.sleep(1)
            verifie("plus aucune manette virtuelle", xinput().keys() == depart.keys(), xinput())

    # --- mauvais codes, sur un canape neuf
    async with Appli("hote2", "--mire") as h, Appli("curieux") as a:
        await h.dit("creer")
        inv = (await h.attend("hote"))["invitation"]
        for nom, texte in (("vide", ""), ("n'importe quoi", "https://evil.com/#ABCD2345"), ("tronquee", inv[:-6]), ("abimee", inv[:20] + ("A" if inv[20] != "A" else "B") + inv[21:])):
            n = len(a.msgs)
            await a.dit("rejoindre", invitation=texte, nom="x")
            e = await a.attend("refus", depuis=n, delai=28)
            verifie(f"invitation {nom} refusee", e, e and e["texte"])
    print("\n%d verifications, %d ratees : %s" % (len(bilan), sum(not o for _, o in bilan), [n for n, o in bilan if not o]))


asyncio.run(main())
