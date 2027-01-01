"""
Faux Canape.exe, pour essayer l'interface toute seule : il parle le protocole de CONTRAT.md.
- « Créer » : joue l'appli de l'hôte, avec 4 faux invités qui s'assoient.
- « Rejoindre » avec l'invitation CANAPE-TEST : joue l'appli d'un invité, avec de vrais flux H264, HEVC, AV1 et Opus.

    py -3 faux.py                 puis http://127.0.0.1:8790/test/ dans Chrome
    py -3 essai.py                les vérifications automatiques et les captures (Chrome sans fenêtre)

Les flux sont fabriqués par ffmpeg au premier lancement, dans appli/tmp/ui/flux.
"""
import asyncio
import ctypes
import gc
import json
import math
import random
import struct
import subprocess
import sys
import time
from pathlib import Path

from aiohttp import WSMsgType, web

UI = Path(__file__).resolve().parent.parent
FLUX = UI.parent / "tmp" / "ui" / "flux"
JETON, INVITATION = "test", "CANAPE-TEST"
H264, HEVC, AV1 = 1, 2, 3
TAILLES = {720: (1280, 720), 1080: (1920, 1080), 1440: (2560, 1440)}

# ---------------------------------------------------------------- flux de test

# des carrés de couleurs connues, pour vérifier le BT.709 plage limitée jusqu'à l'écran
CARRES = [("red", (255, 0, 0)), ("0x00FF00", (0, 255, 0)), ("blue", (0, 0, 255)), ("white", (255, 255, 255)),
          ("black", (0, 0, 0)), ("0x808080", (128, 128, 128)), ("0x202020", (32, 32, 32)), ("0xDFAC34", (223, 172, 52))]
ENC = {H264: ("h264", "h264_nvenc", ["-profile:v", "high"], "libx264"), HEVC: ("hevc", "hevc_nvenc", [], "libx265"),
       AV1: ("ivf", "av1_nvenc", [], "libsvtav1")}


def ffmpeg(*a):
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *a], check=True)


def fichier(codec, h):
    ext, enc, opts, secours = ENC[codec]
    f = FLUX / f"{ext}_{h}.{ext}"
    if not f.exists():
        FLUX.mkdir(parents=True, exist_ok=True)
        w = TAILLES[h][0]
        boites = ",".join(f"drawbox=x={40 + 80 * i}:y=40:w=80:h=80:color={c}:t=fill" for i, (c, _) in enumerate(CARRES))
        avant = ["-f", "lavfi", "-i", f"testsrc2=s={w}x{h}:r=60:d=4", "-vf",
                 f"format=rgb24,{boites},scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-colorspace", "bt709",
                 "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]
        apres = ["-bf", "0", "-g", "60", "-b:v", f"{h * h // 70}k"]
        apres += ["-f", "ivf"] if codec == AV1 else ["-bsf:v", f"{ext}_metadata=aud=insert", "-f", ext]
        try:
            ffmpeg(*avant, "-c:v", enc, "-preset", "p4", "-tune", "ull", *opts, *apres, str(f))
        except subprocess.CalledProcessError:  # pas de carte NVIDIA : sur le processeur
            ffmpeg(*avant, "-c:v", secours, *apres, str(f))
    return f


def nals(b):
    """(debut, fin, octet d'entête) de chaque NAL d'un flux Annex B, code de départ compris."""
    pos, i = [], b.find(b"\0\0\1")
    while i >= 0:
        pos.append(i - 1 if i and b[i - 1] == 0 else i)
        i = b.find(b"\0\0\1", i + 3)
    return [(p, q, b[b.index(b"\1", p) + 1]) for p, q in zip(pos, pos[1:] + [len(b)])]


def images(codec, h):
    """Le flux découpé image par image : [(image clé ?, octets)]."""
    b, r = fichier(codec, h).read_bytes(), []
    if codec == AV1:  # IVF : 32 octets, puis 12 octets d'entête par image. Clé = contient un "sequence header"
        p = 32
        while p < len(b):
            n = struct.unpack_from("<I", b, p)[0]
            r.append((sequence(b[p + 12:p + 12 + n]), b[p + 12:p + 12 + n]))
            p += 12 + n
        return r
    genre = (lambda o: o & 31) if codec == H264 else (lambda o: o >> 1 & 63)
    aud, cles = (9, {5}) if codec == H264 else (35, set(range(16, 22)))
    for p, q, o in nals(b):
        if genre(o) == aud:
            r.append([False, b""])
            continue
        r[-1][0] |= genre(o) in cles
        r[-1][1] += b[p:q]
    return [tuple(x) for x in r]


def sequence(tu):
    p = 0
    while p < len(tu):
        o, p = tu[p], p + 1 + (tu[p] >> 2 & 1)
        n = k = 0
        while True:
            x, p = tu[p], p + 1
            n |= (x & 127) << k
            k += 7
            if x < 128:
                break
        if o >> 3 & 15 == 1:
            return True
        p += n
    return False


CACHE = {}


def tout_prepare():
    for c in ENC:
        for h in TAILLES:
            CACHE[c, h] = images(c, h)
    gc.collect()
    gc.freeze()  # sinon Python fait des pauses en plein son


def opus():
    f = FLUX / "son.ogg"
    if not f.exists():
        FLUX.mkdir(parents=True, exist_ok=True)
        ffmpeg("-f", "lavfi", "-i", "sine=f=440:r=48000:d=8", "-ac", "2", "-c:a", "libopus", "-b:a", "128k",
               "-frame_duration", "10", "-application", "lowdelay", "-f", "ogg", str(f))
    b, p, r, reste = f.read_bytes(), 0, [], b""
    while p < len(b):
        n = b[p + 26]
        q = p + 27 + n
        for taille in b[p + 27:q]:
            reste += b[q:q + taille]
            q += taille
            if taille < 255:
                r.append(reste)
                reste = b""
        p = q
    return r[2:-1]  # sans les 2 entêtes, ni le dernier paquet (raccourci)


def apercus(n=30, w=480, h=270):
    f = FLUX / "apercu.rgba"
    if not f.exists():
        FLUX.mkdir(parents=True, exist_ok=True)
        ffmpeg("-f", "lavfi", "-i", f"testsrc2=s={w}x{h}:r=10", "-frames:v", str(n), "-pix_fmt", "rgba", "-f", "rawvideo", str(f))
    b = f.read_bytes()
    return [struct.pack("<BBHHH", 3, 0, 0, w, h) + b[i:i + w * h * 4] for i in range(0, len(b), w * h * 4)]


# ---------------------------------------------------------------- l'appli imitée

class Faux:
    """Une fausse appli par page. Les essais lisent `recus` et tournent les boutons (perd, casse, bouche...)."""
    def __init__(self, ws):
        self.ws, self.recus, self.taches, self.role = ws, [], [], None
        self.flux = random.randrange(1 << 20)
        self.codec = self.h = self.force = None   # force : codec imposé par l'essai
        self.fps, self.saute, self.casse, self.perd, self.perd_son, self.bouche = 60, False, 0, 0, 0, 0
        self.presse, self.monte, self.stats, self.max = None, True, [], 1440
        self.t0 = time.perf_counter()

    async def tx(self, **m):
        if not self.ws.closed:
            await self.ws.send_str(json.dumps(m))

    async def bin(self, b):
        if not self.ws.closed:
            await self.ws.send_bytes(b)

    def tache(self, c):
        self.taches.append(asyncio.create_task(c))

    def arrete(self):
        for t in self.taches:
            t.cancel()
        self.taches, self.role, self.codec, self.h = [], None, None, None

    def pts(self):
        return int((time.perf_counter() - self.t0) * 1e6)

    async def recoit(self, m):
        k = m.get("type")
        self.recus.append(m)
        if k == "presse":
            await self.accueil()
        elif k == "creer":
            self.role = "hote"
            await self.tx(type="hote", code="K7RM42XT", invitation=INVITATION, manettes=self.manettes, codecs=[1, 2, 3],
                          ecrans=[dict(id="a", nom="Écran 1", w=2560, h=1440, principal=True), dict(id="b", nom="Écran 2", w=1920, h=1080, principal=False)][:self.ecrans],
                          apps=[dict(pid=4242, nom="Rocket League"), dict(pid=17, nom="Spotify"), dict(pid=18, nom="Un jeu avec un nom vraiment très long pour rien")])
            if self.monte:
                self.tache(self.invites())
        elif k == "rejoindre":
            await asyncio.sleep(.4)
            if INVITATION not in m["invitation"]:
                return await self.tx(type="refus", texte="Cette invitation n'est plus bonne. Demande-lui la nouvelle.")
            self.role = "invite"
            await self.tx(type="entre", nom=m["nom"].strip()[:20])
            self.gens = [dict(id=7, nom=m["nom"].strip()[:20], place=1)]
            await self.roster()
            await self.tx(type="kbm", on=False)
            await self.tx(type="status", texte="L'écran n'est pas encore partagé. Ça arrive.")
            if self.monte:
                self.tache(self.partie())
        elif k == "quitter":
            self.arrete()
        elif k == "plein_ecran":
            await self.tx(type="plein_ecran", on=bool(m["on"]))
        elif k == "want":
            self.want = m
            if self.h:
                self.choisit()
        elif k == "image_cle":
            self.saute = True
        elif k == "stats":
            self.stats.append(m)
        elif k == "copier":
            await self.tx(type="copie")
        elif k == "ecran":
            self.tele = m["on"]
            await self.tx(type="ecran", on=m["on"])
            if m["on"]:
                self.tache(self.apercu())
        elif k == "son":
            self.sonne = m["on"]
            await self.tx(type="son", on=m["on"], exclu="Discord" if m.get("source") == "tout" else None, niveau=0)
            if m["on"]:
                self.tache(self.niveaux())
        elif k == "virer":
            await self.tx(type="viewer-left", id=m["id"])
            self.partis.add(m["id"])

    ordures, manettes = 0, True
    ecrans, tele, sonne, partis = 1, False, False, frozenset()

    async def accueil(self):
        await self.tx(type="accueil", version="2.0.0", presse=self.presse)

    # ---- côté hôte
    async def invites(self):
        self.partis = set()
        noms = ["Sam", "Léa", "Maxime le grand", "Zoé"]
        for i, n in enumerate(noms):
            await asyncio.sleep(.35)
            await self.tx(type="viewer", id=i + 1, nom=n, place=(1, 3, 0, 4)[i], want=dict(res=1080, codecs=[3, 2, 1]))
        while True:
            for i in range(4):
                if i + 1 in self.partis:
                    continue
                o = self.tele
                await self.tx(type="viewer-info", id=i + 1, h=(1080, 1440, 720, 1080)[i] if o else 0, fps=(60, 60, 58, 41)[i] if o else 0,
                              mbps=12.4, rtt=(8, 24, 61, 118)[i], direct=i != 2, codec=(3, 2, 1, 3)[i], sature=i == 3, manette=i != 2)
                if i == 0:
                    await self.tx(type="manette", id=1)
            await asyncio.sleep(1)

    async def apercu(self):
        ims, i = apercus(), 0
        while self.tele:
            await self.bin(ims[i % len(ims)])
            i += 1
            await asyncio.sleep(.1)

    async def niveaux(self):
        while self.sonne:
            await self.tx(type="son", on=True, exclu="Discord", niveau=abs(math.sin(time.time() * 2)) * .6)
            await asyncio.sleep(.2)

    # ---- côté invité
    async def roster(self):
        await self.tx(type="roster", you=7, list=self.gens)

    async def partie(self):
        for i, (n, p) in enumerate([("Léa", 3), ("Maxime le grand", 0), ("Zoé", 4)]):
            await asyncio.sleep(.5)
            self.gens.append(dict(id=20 + i, nom=n, place=p))
            await self.roster()
        await asyncio.sleep(1.5)
        await self.image(True)

    async def image(self, on):
        if not on:
            self.h = None
            return await self.tx(type="status", texte="L'écran n'est plus partagé.")
        self.choisit()
        await self.tx(type="image", on=True)
        if not any(t.get_name() == "video" and not t.done() for t in self.taches):
            for n, c in (("video", self.video()), ("son", self.son()), ("lien", self.lien())):
                self.tache(c)
                self.taches[-1].set_name(n)

    def choisit(self):
        """Comme la vraie appli : meilleure taille permise, premier codec voulu. Nouvel encodeur = nouveau flux."""
        w = getattr(self, "want", dict(res=1080, codecs=[1]))
        c, h = self.force or w["codecs"][0], min(w["res"], self.max)
        if (c, h) != (self.codec, self.h):
            self.codec, self.h = c, h
            self.flux += 1

    async def video(self):
        flux, i, seq, t = None, 0, 0, time.perf_counter()
        while True:
            t += 1 / self.fps
            await dort(t)
            if self.h is None:
                continue
            if self.bouche:  # la connexion se bouche : plus rien pendant un moment, puis tout d'un coup
                await asyncio.sleep(self.bouche)
                self.bouche = 0
            k = (self.codec, self.h)
            if k not in CACHE:  # (à préparer avant pour ne rien bloquer : voir `tout_prepare`)
                CACHE[k] = images(*k)
                t = time.perf_counter()
            ims, (w, h) = CACHE[k], TAILLES[self.h]
            if flux != self.flux:
                flux, i, seq = self.flux, 0, 0
            if self.saute:
                self.saute, i = False, i + -i % 60
            cle, d = ims[i % len(ims)]
            if self.ordures:  # plus rien de lisible
                self.ordures -= 1
                d = bytes(random.randrange(256) for _ in range(3000))
            if self.casse:
                self.casse -= 1
                n = len(d) // 3
                d = d[:40] + bytes(random.randrange(256) for _ in range(min(n, 60000))) + d[40 + n:]
            i += 1
            seq += 1
            if self.perd:
                self.perd -= 1
                continue
            await self.bin(struct.pack("<BBBBHHIIQ", 1, cle, k[0], 0, w, h, seq, flux, self.pts()) + d)

    async def son(self):
        p, i, t = opus(), 0, time.perf_counter()
        while True:
            t += .01
            await dort(t)
            i += 1
            if self.h is None:
                continue
            while self.bouche:
                await asyncio.sleep(.005)
            if self.perd_son:
                self.perd_son -= 1
                continue
            await self.bin(struct.pack("<BBHIQ", 2, 0, 0, i, self.pts()) + p[i % len(p)])

    async def lien(self):
        while True:
            await self.tx(type="lien", rtt=12.4, direct=True, mbps=14.2)
            await asyncio.sleep(1)


async def dort(t):
    d = t - time.perf_counter()
    if d > 0:
        await asyncio.sleep(d)


# ---------------------------------------------------------------- serveur local

def serveur(nouveau=lambda f: None, extra=()):
    async def fic(req):
        n = req.match_info["f"] or "index.html"
        if n not in ("index.html", "style.css", "app.js"):
            raise web.HTTPNotFound()
        return web.Response(body=(UI / n).read_bytes(), headers={"Cache-Control": "no-store"}, charset="utf-8",
                            content_type={"l": "text/html", "s": "text/javascript"}[n[-1]] if n[-2:] != "ss" else "text/css")

    async def ws(req):
        s = web.WebSocketResponse(compress=False, max_msg_size=1 << 20)
        await s.prepare(req)
        f = Faux(s)
        nouveau(f)
        await f.accueil()
        try:
            async for m in s:
                if m.type == WSMsgType.TEXT:
                    await f.recoit(json.loads(m.data))
        finally:
            f.arrete()
        return s

    app = web.Application()
    app.add_routes([web.get(f"/{JETON}/ws", ws), *extra, web.get(f"/{JETON}/{{f:.*}}", fic)])
    return app


async def ouvre(app, port):
    if sys.platform == "win32":  # sinon Windows arrondit les attentes à 15 ms
        ctypes.windll.winmm.timeBeginPeriod(1)
    r = web.AppRunner(app)
    await r.setup()
    await web.TCPSite(r, "127.0.0.1", port).start()
    return r


async def main():
    def nouveau(f):
        f.presse = INVITATION if "--presse" in sys.argv else None
        f.ecrans = 2 if "--ecrans" in sys.argv else 1
    tout_prepare()
    await ouvre(serveur(nouveau), 8790)
    print(f"http://127.0.0.1:8790/{JETON}/   (invitation : {INVITATION})", flush=True)
    await asyncio.Event().wait()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        pass
