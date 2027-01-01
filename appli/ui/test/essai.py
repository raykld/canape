"""
Vérifie l'interface pour de vrai, dans Chrome sans fenêtre, contre le faux serveur (faux.py).
    py -3 essai.py [accueil invite video son entrees hote captures ...]      (rien = tout)
Les captures d'écran vont dans appli/tmp/ui.
"""
import asyncio
import sys
import time

import faux
from playwright.async_api import async_playwright

sys.stdout.reconfigure(encoding="utf-8")
PORT, SORTIE = 8792, faux.UI.parent / "tmp" / "ui"
URL = f"http://127.0.0.1:{PORT}/{faux.JETON}/"
TAILLES = [(1120, 860), (1600, 900), (2560, 1440)]
# les lampes toujours au même endroit, pour pouvoir comparer deux captures
GEL = "document.getAnimations().filter(a=>a.animationName==='lampe').forEach(a=>{a.pause();a.currentTime=0})"
rates = []


def verifie(ok, quoi, detail=""):
    print("  ok   " if ok else "  RATÉ ", quoi, detail, flush=True)
    if not ok:
        rates.append(quoi)


class Banc:
    """Un Chrome, et la fausse appli de la dernière page ouverte dans `f`."""
    regle = staticmethod(lambda f: None)

    def nouveau(self, f):
        self.f = f
        self.regle(f)

    async def page(self, regle=lambda f: None, taille=TAILLES[0], script=None, **ctx):
        self.regle = regle
        c = await self.b.new_context(viewport=dict(width=taille[0], height=taille[1]), **ctx)
        p = await c.new_page()
        self.erreurs = []
        p.on("pageerror", lambda e: self.erreurs.append(str(e)))
        p.on("console", lambda m: self.erreurs.append(m.text) if m.type in ("error", "warning") else None)
        if script:
            await p.add_init_script(script)
        await p.goto(URL)
        await self.jusqua(p, "document.querySelector('#ver').textContent")
        return p

    async def rejoint(self, p, nom="Sam", inv=faux.INVITATION):
        await p.fill("#n", nom)
        await p.fill("#c", inv)
        await p.keyboard.press("Enter")

    async def en_jeu(self, regle=lambda f: None, res="1080", force=None, script="", **k):
        def r(f):
            f.force = force
            regle(f)
        p = await self.page(r, script=f"localStorage.image='{res}';" + script, **k)
        await self.rejoint(p)
        try:
            await p.wait_for_selector("body.live", timeout=9000)
        except Exception:
            e = await p.evaluate("({classes:document.body.className,cle,veut,conf,dec:dec?.state,flux,seq,vol:vol.size,prevu,cache:document.hidden,recu:performance.now()-recu,sorti:performance.now()-sorti,...M,msg:$('msg').textContent})")
            raise TimeoutError(f"pas d'image : {e} ; reçus {[m['type'] for m in self.f.recus][-8:]} ; flux {self.f.codec} {self.f.h} ; erreurs {self.erreurs}")
        return p

    async def photo(self, p, nom, avant=None, tailles=TAILLES):
        d = p.viewport_size
        for w, h in tailles:
            await p.set_viewport_size(dict(width=w, height=h))
            await p.wait_for_timeout(700)
            if avant:
                await p.evaluate(avant)
                await p.wait_for_timeout(900)
            await p.evaluate(GEL)
            await p.wait_for_timeout(150)
            await p.screenshot(path=SORTIE / f"{nom}_{w}x{h}.png")
        await p.set_viewport_size(d)

    async def jusqua(self, p, js, ms=4000):
        """(wait_for_function passe par eval, que la CSP de la page interdit, et tant mieux)"""
        fin = time.time() + ms / 1000
        while time.time() < fin:
            if await p.evaluate(js):
                return True
            await p.wait_for_timeout(15)
        raise TimeoutError(js)

    async def attend(self, quoi, ms=3000):
        fin = time.time() + ms / 1000
        while time.time() < fin:
            if quoi():
                return True
            await asyncio.sleep(.02)
        return False

    def entrees(self):
        return [m["e"] for m in self.f.recus if m.get("type") == "input"]


# ---------------------------------------------------------------- les essais

async def accueil(t):
    p = await t.page()
    verifie(await p.evaluate("document.activeElement.id") == "n", "le curseur attend le pseudo")
    verifie(await p.text_content("#ver") == "v2.0.0", "version affichée")
    await p.keyboard.press("Enter")
    verifie("pseudo" in await p.text_content("#msg") and not any(m["type"] == "rejoindre" for m in t.f.recus), "Entrée sans pseudo : message, rien n'est envoyé")
    await p.fill("#n", "Sam")
    verifie(await p.text_content("#me") == "S", "la tête prend l'initiale")
    await p.keyboard.press("Enter")
    verifie("invitation" in await p.text_content("#msg"), "Entrée sans invitation : message")
    await p.click("#coller")
    await p.wait_for_timeout(200)
    verifie("Rien à coller" in await p.text_content("#msg"), "Coller sans rien dans le presse-papiers")
    verifie(not await p.evaluate("SI[2].classList.contains('in')"), "personne sur le canapé tant qu'il n'y a pas d'invitation")
    t.f.presse = faux.INVITATION
    await p.click("#coller")
    await p.wait_for_timeout(200)
    verifie(await p.input_value("#c") == faux.INVITATION and await p.evaluate("SI[2].classList.contains('in')"), "Coller remplit l'invitation, l'hôte s'assoit")
    await p.fill("#c", "n'importe quoi")
    await p.keyboard.press("Enter")
    await p.wait_for_timeout(150)
    verifie(await p.text_content("#go") == "Annuler" and await p.is_disabled("#creer"), "pendant la connexion : bouton Annuler")
    await p.wait_for_timeout(700)
    verifie("plus bonne" in await p.text_content("#msg") and await p.text_content("#go") == "Rejoindre", "refus : le texte de l'appli, et on peut réessayer")
    await p.context.close()
    p = await t.page(lambda f: setattr(f, "presse", faux.INVITATION), script="localStorage.pseudo='Léa'")
    await p.wait_for_timeout(200)
    verifie(await p.input_value("#c") == faux.INVITATION and "presse-papiers" in await p.text_content("#msg"), "invitation du presse-papiers préremplie")
    verifie(await p.input_value("#n") == "Léa" and await p.evaluate("document.activeElement.id") == "go", "pseudo gardé, Rejoindre prêt sous Entrée")
    await p.keyboard.press("Enter")
    verifie(await t.attend(lambda: any(m["type"] == "rejoindre" and m["nom"] == "Léa" for m in t.f.recus)), "Entrée rejoint")
    await p.wait_for_selector("body.in-room")
    verifie(await p.text_content("#hi") == "Tu es installé, Léa", "accepté : la salle d'attente")
    verifie(not t.erreurs, "aucune erreur dans la console", t.erreurs)
    await p.context.close()


async def invite(t):
    p = await t.page(lambda f: setattr(f, "monte", False))
    await t.rejoint(p, "Sam")
    await p.wait_for_selector("body.in-room")
    a = await p.evaluate("SI[1].querySelector('.head').getAnimations().length")
    verifie(a >= 1, "la tête saute de la carte vers sa place")
    verifie("pas encore partagé" in await p.text_content("#wmsg"), "message d'attente")
    mechant = "<img src=x onerror=window.pirate=1>"
    t.f.gens += [dict(id=20, nom=mechant, place=3), dict(id=21, nom="Zoé", place=4)]
    await t.f.roster()
    await p.wait_for_timeout(300)
    verifie(await p.text_content("#room .seat:nth-child(5) .plate") == mechant and not await p.evaluate("window.pirate"), "un pseudo piégé reste du texte")
    verifie(await p.evaluate("SI.map(s=>+s.classList.contains('in')).join('')") == "01111", "les bonnes places sont prises")
    t.f.gens.pop()
    await t.f.roster()
    await p.wait_for_timeout(100)
    verifie(await p.evaluate("SI.map(s=>+s.classList.contains('in')).join('')") == "01110", "un départ libère la place")
    verifie(await t.attend(lambda: hasattr(t.f, "want")), "want envoyé", getattr(t.f, "want", None))
    await t.f.image(True)
    await p.wait_for_selector("body.live")
    verifie(await p.evaluate("document.activeElement.id") == "v", "l'image s'ouvre et prend le clavier")
    await t.f.image(False)
    await p.wait_for_timeout(200)
    verifie(not await p.evaluate("B.contains('live')") and "plus partagé" in await p.text_content("#wmsg"), "partage coupé : retour à l'attente")
    await t.f.image(True)
    await p.wait_for_selector("body.live")
    await t.f.tx(type="coupe", texte="L'hôte a fermé le canapé.")
    await p.wait_for_timeout(300)
    verifie(await p.evaluate("!B.contains('live')&&!B.contains('in-room')&&!dec&&!ac") and "fermé" in await p.text_content("#msg"), "coupé par l'hôte : accueil avec le message, tout est arrêté")
    t.f.arrete()
    await p.keyboard.press("Enter")
    await p.wait_for_selector("body.in-room")
    verifie(await p.evaluate("SI[1].classList.contains('in')"), "on peut revenir tout de suite")
    await p.wait_for_timeout(1200)
    await p.click("#part")
    verifie(await t.attend(lambda: t.f.recus[-1]["type"] == "quitter") and "quitté" in await p.text_content("#msg"), "Quitter depuis l'attente")
    await t.f.ws.close()
    await p.wait_for_timeout(200)
    verifie(await p.is_visible("#dead") and "Canapé est arrêté" in await p.text_content("#dead"), "le fil avec l'appli tombe : « Canapé est arrêté »")
    verifie(not t.erreurs, "aucune erreur dans la console", t.erreurs)
    await p.context.close()


async def mesure(p, s=3):
    """Moyenne des statistiques de la page sur quelques secondes."""
    r = []
    for _ in range(s):
        await p.wait_for_timeout(1000)
        r.append(await p.evaluate("({fps:stat.fps,n:stat.decodees,d:stat.decode_ms,r:stat.retard_ms,h:stat.h,c:stat.codec})"))
    n = len(r)
    return dict(decodees=round(sum(x["n"] for x in r) / n, 1), fps=round(sum(x["fps"] for x in r) / n, 1), decode_ms=round(sum(x["d"] for x in r) / n, 1), arrivee_affichage_ms=round(sum(x["r"] for x in r) / n, 1), h=r[-1]["h"], codec=r[-1]["c"])


async def video(t):
    p = await t.en_jeu()
    w = t.f.want
    verifie(w["codecs"][-1] == 1 and w["codecs"] == sorted(w["codecs"], reverse=True), "codecs annoncés, le meilleur d'abord", w)
    await p.wait_for_timeout(500)
    for c, h in ((1, 1080), (2, 1080), (3, 1080), (3, 720), (2, 1440), (1, 1440), (3, 1440)):
        t.f.force, t.f.max = c, h
        await p.evaluate("$('qs').value='1440';$('qs').onchange()")
        t.f.choisit()
        await t.jusqua(p, f"$('v').height==={h}&&conf[0]==='{c}'&&M.n>0")
        await p.wait_for_timeout(700)
        m = await mesure(p, 2)
        # (sur un écran à 60 Hz, deux images tombent parfois dans le même rafraîchissement : on montre la plus récente)
        verifie(m["decodees"] >= 58 and m["fps"] >= 54 and m["h"] == h, f"bascule à chaud vers {faux.ENC[c][0]} {h}p", m)
    verifie(await p.evaluate("M.pannes+M.reprises") == 0, "sans une seule panne de décodeur")
    # couleurs jusqu'à l'écran
    px = await p.evaluate("""()=>{const c=$('v'),o=new OffscreenCanvas(c.width,c.height).getContext('2d',{willReadFrequently:true});o.drawImage(c,0,0);return[...Array(8)].map((_,i)=>[...o.getImageData(80+80*i,80,1,1).data].slice(0,3))}""")
    e = max(abs(a - b) for x, y in zip(px, [c for _, c in faux.CARRES]) for a, b in zip(x, y))
    verifie(e <= 3, "couleurs justes (BT.709, plage limitée)", f"écart max {e}/255")
    # même codec, même taille, encodeur recréé
    t.f.flux += 1
    await p.wait_for_timeout(500)
    verifie(await p.evaluate("M.pannes") == 0, "nouvel encodeur de même taille : rien ne casse")
    # images perdues
    a = await p.evaluate("M.perdues")
    t.f.perd = 3
    await p.wait_for_timeout(150)
    n = sum(m["type"] == "image_cle" for m in t.f.recus)
    await p.wait_for_timeout(600)
    verifie(await p.evaluate("M.perdues") == a + 3 and n >= 1, "3 images perdues : image clé demandée")
    m = await mesure(p, 1)
    verifie(m["fps"] >= 55, "et ça repart", m)
    # données abîmées, pour chaque codec
    for c in (1, 2, 3):
        t.f.force, t.f.max = c, 1080
        t.f.choisit()
        await p.wait_for_timeout(800)
        a = await p.evaluate("M.pannes")
        t.f.casse = 5
        await p.wait_for_timeout(1500)
        b, m = await p.evaluate("M.pannes"), await mesure(p, 1)
        verifie(m["fps"] >= 55, f"5 images abîmées en {faux.ENC[c][0]} : ça repart", f"{b - a} panne(s) du décodeur, {m}")
    for c in (1, 2, 3):
        t.f.force = c
        t.f.choisit()
        await p.wait_for_timeout(800)
        a = await p.evaluate("M.pannes")
        t.f.ordures = 4
        await p.wait_for_timeout(1500)
        b, m = await p.evaluate("M.pannes"), await mesure(p, 1)
        verifie(m["fps"] >= 50 and await p.evaluate("!cle&&conf[0]") == str(c), f"4 images illisibles en {faux.ENC[c][0]} : ça repart", f"{b - a} panne(s) du décodeur, {m}")
    await p.evaluate("panne(+conf[0],'panne volontaire')")
    t0 = time.time()
    await t.jusqua(p, "dec&&sorti>ouvert&&!cle", 2000)
    verifie(True, "panne volontaire du décodeur : image revenue", f"en {round((time.time() - t0) * 1000)} ms")
    # la connexion se bouche puis tout arrive d'un coup
    t.f.bouche = 2.6
    await p.wait_for_timeout(2100)
    verifie("saute" in await p.text_content("#toast") and await p.evaluate("$('toast').classList.contains('show')"), "plus rien n'arrive : « La connexion saute »")
    await p.wait_for_timeout(1500)
    verifie(await p.evaluate("vol.size<4&&!$('toast').classList.contains('show')"), "et ça se rattrape sans file d'attente")
    print("  info ", await p.evaluate("({...M})"), t.erreurs[:4])
    await p.context.close()


async def tenue(t):
    """1440p à 60 images/s pendant 20 s."""
    for c in (3, 2, 1):
        p = await t.en_jeu(res="1440", force=c, taille=(2560, 1440))
        await p.wait_for_timeout(1500)
        await p.evaluate("window.L=[];{const d=dessine;let a=0;(function r(){const t=performance.now();if(a)L.push(t-a);a=t;requestAnimationFrame(r)})()}")
        m = await mesure(p, 7)
        verifie(m["decodees"] >= 59 and m["fps"] >= 50 and m["h"] == 1440 and await p.evaluate("M.pannes+M.reprises") == 0, f"1440p60 tenu 7 s en {faux.ENC[c][0]}", f"{m} remplacées {await p.evaluate('M.remplacees')} pannes {await p.evaluate('M.pannes')} pire rafraîchissement {round(await p.evaluate('Math.max(...L)'), 1)} ms")
        await p.context.close()


# copie de la sortie du tampon, pour chercher les trous et les clics dans une note pure
ECOUTE = """async()=>{const u=URL.createObjectURL(new Blob([`registerProcessor('oreille',class extends AudioWorkletProcessor{constructor(){super();this.b=[]}process([i]){if(i[0]){this.b.push(i[0].slice());if(this.b.length>=100){this.port.postMessage(this.b);this.b=[]}}return true}})`],{type:'text/javascript'}));
await ac.audioWorklet.addModule(u);const o=new AudioWorkletNode(ac,'oreille',{numberOfOutputs:0});window.S=[];o.port.onmessage=e=>{for(const x of e.data)S.push(...x)};tampon.connect(o)}"""
ANALYSE = """()=>{const s=S;S=[];let pic=0,saut=0,zero=0,suite=0,trous=0;for(let i=1;i<s.length;i++){pic=Math.max(pic,Math.abs(s[i]));saut=Math.max(saut,Math.abs(s[i]-s[i-1]));if(Math.abs(s[i])<1e-5&&Math.abs(s[i-1])<1e-5){suite++;if(suite===48)trous++;zero++}else suite=0}
return{secondes:s.length/48000,pic,saut,normal:pic*2*Math.PI*440/48000,trous,silence_ms:zero/48}}"""


async def son(t):
    p = await t.en_jeu()
    await t.jusqua(p, "stat.son", 8000)
    await p.evaluate(ECOUTE)
    await p.wait_for_timeout(1000)
    # les arrivées, pour savoir à qui la faute s'il y a un trou : au faux serveur (Python, PC chargé) ou à la page
    await p.evaluate("window.E=window.T=0;{const f=son;let d=0;son=b=>{const t=performance.now();if(d)E=Math.max(E,t-d);d=t;f(b)};new PerformanceObserver(l=>{for(const e of l.getEntries())T=Math.max(T,e.duration)}).observe({type:'longtask'})}S=[]")
    await p.wait_for_timeout(12000)
    a, s = await p.evaluate(ANALYSE), await p.evaluate("stat.son")
    ecart, tache = await p.evaluate("[Math.round(E),Math.round(T)]")
    verifie(a["pic"] > .05 and (a["trous"] == 0 or ecart > s["cible"]), "12 s de son sans trou (sauf si le faux serveur s'est arrêté plus longtemps que le tampon)", f"{a}, plus grand écart entre deux paquets {ecart} ms, tâche la plus longue de la page {tache} ms")
    verifie(a["saut"] < a["normal"] * 1.6, "ni clic", f"plus grand saut {a['saut']:.4f}, note pure {a['normal']:.4f}")
    verifie(s["niveau"] < 55 or ecart > 30, "tampon court (il ne grandit que si les paquets tremblent)", s)
    t.f.perd_son = 1
    await p.wait_for_timeout(1000)
    a = await p.evaluate(ANALYSE)
    verifie(a["trous"] == 0 and a["saut"] < a["normal"] * 2.2, "un paquet perdu : bouché sans clic", a)
    t.f.perd_son = 4
    await p.wait_for_timeout(1000)
    a = await p.evaluate(ANALYSE)
    verifie(a["saut"] < a["normal"] * 2.2, "4 paquets perdus d'un coup : pas de clic", a)
    t.f.bouche = .3
    await p.wait_for_timeout(3000)
    a, s = await p.evaluate(ANALYSE), await p.evaluate("stat.son")
    verifie(a["saut"] < a["normal"] * 2.2 and s["niveau"] < s["cible"] + 40, "blocage de 300 ms : pas de clic, et le retard est rattrapé", f"{a} {s}")
    await p.evaluate("$('vs').value=0;volume()")
    await p.wait_for_timeout(300)
    verifie(await p.evaluate("gain.gain.value") < .001, "le volume coupe le son")
    await p.context.close()


MANETTE = """window.P=null;navigator.getGamepads=()=>[P];window.pad=(b=[],a=[0,0,0,0])=>P={connected:true,mapping:'standard',axes:a,buttons:[...Array(17)].map((_,i)=>({pressed:b.includes(i),value:b.includes(i)?1:0}))};"""


async def entrees(t):
    p = await t.en_jeu(res="1080", taille=(1600, 1000))
    await p.wait_for_timeout(900)
    await p.mouse.move(800, 500)
    await p.keyboard.press("KeyA")
    await p.wait_for_timeout(100)
    verifie(not any(e["t"] in "mbkrw" for e in t.entrees()), "rien ne part tant que l'hôte n'a pas autorisé")
    verifie(await p.is_disabled("#k") and await p.text_content("#k") == "Clavier non autorisé", "bouton clavier grisé")
    await t.f.tx(type="kbm", on=True)
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#k") == "Clavier activé" and await p.is_visible("#pill"), "autorisé : bouton actif, la barre se montre")
    t.f.recus.clear()
    # 1600x1000 pour une image 16:9 : 50 px de bandes noires en haut et en bas
    await p.mouse.move(800, 500)
    await p.mouse.move(400, 275)
    await p.wait_for_timeout(60)
    m = [e for e in t.entrees() if e["t"] == "m"][-1]
    verifie(abs(m["x"] - .25) < .002 and abs(m["y"] - .25) < .002, "souris absolue juste, bandes noires comprises", m)
    await p.mouse.move(400, 990)
    await p.wait_for_timeout(60)
    verifie([e for e in t.entrees() if e["t"] == "m"][-1]["y"] == 1, "au-delà de l'image : bloquée au bord")
    await p.mouse.move(700, 600)
    t.f.recus.clear()
    for b in ("left", "right", "middle"):
        await p.mouse.click(700, 600, button=b)
    await p.mouse.wheel(0, 100)
    await p.wait_for_timeout(100)
    b = [(e["b"], e["d"]) for e in t.entrees() if e["t"] == "b"]
    verifie(b == [(0, 1), (0, 0), (2, 1), (2, 0), (1, 1), (1, 0)], "clics gauche, droit, molette", b)
    verifie([e["y"] for e in t.entrees() if e["t"] == "w"] == [-120], "un cran de molette = 120")
    t.f.recus.clear()
    cdp = await p.context.new_cdp_session(p)
    for bt, n in (("back", 8), ("forward", 16)):
        for ty in ("mousePressed", "mouseReleased"):
            await cdp.send("Input.dispatchMouseEvent", dict(type=ty, x=700, y=600, button=bt, buttons=n if ty == "mousePressed" else 0, clickCount=1))
    await p.wait_for_timeout(100)
    b = [(e["b"], e["d"]) for e in t.entrees() if e["t"] == "b"]
    verifie(b == [(3, 1), (3, 0), (4, 1), (4, 0)], "boutons souris 3 et 4", b)
    t.f.recus.clear()
    await p.keyboard.down("ShiftLeft")
    await p.keyboard.press("KeyQ")
    await p.keyboard.press("F5")
    await p.keyboard.press("Tab")
    await p.keyboard.press("Escape")
    await p.wait_for_timeout(100)
    k = [(e["c"], e["d"]) for e in t.entrees() if e["t"] == "k"]
    verifie(k == [("ShiftLeft", 1), ("KeyQ", 1), ("KeyQ", 0), ("F5", 1), ("F5", 0), ("Tab", 1), ("Tab", 0), ("Escape", 1), ("Escape", 0)], "clavier par code physique, F5, Tab et Échap vont au jeu", k)
    await p.evaluate("dispatchEvent(new Event('blur'))")
    await p.wait_for_timeout(60)
    verifie(t.entrees()[-1] == {"t": "up"}, "fenêtre quittée : tout est relâché")
    await p.keyboard.up("ShiftLeft")
    # souris verrouillée
    t.f.recus.clear()
    await p.mouse.move(800, 5)
    await p.wait_for_timeout(700)
    # (jamais de vrai verrouillage ici : même sans fenêtre, Chrome irait chercher la souris de la personne devant le PC)
    await p.evaluate("""{let e=null;const dit=x=>{e=x;document.dispatchEvent(new Event('pointerlockchange'))};Object.defineProperty(document,'pointerLockElement',{get:()=>e});
v.requestPointerLock=async o=>{window.demandes=(window.demandes||0)+1;if(o)throw new DOMException('','NotSupportedError');dit(v)};document.exitPointerLock=()=>dit(null)}""")
    await p.click("#l")
    await p.wait_for_timeout(300)
    v = await p.evaluate("locked()")
    await p.mouse.move(700, 500)
    await p.wait_for_timeout(100)
    t.f.recus.clear()
    await p.mouse.move(730, 480)
    await p.wait_for_timeout(100)
    r = [e for e in t.entrees() if e["t"] == "r"]
    verifie(v and await p.evaluate("demandes") == 2 and (sum(e["x"] for e in r), sum(e["y"] for e in r)) == (30, -20), "souris pour jeu : mouvements relatifs", r)
    t.f.recus.clear()
    await p.evaluate("document.exitPointerLock()")
    await p.wait_for_timeout(300)
    k = [e.get("c") for e in t.entrees() if e["t"] == "k"]
    verifie(k == ["Escape", "Escape"], "souris libérée par Échap : le jeu reçoit Échap quand même", k)
    # plein écran
    t.f.recus.clear()
    await p.evaluate("v.focus()")
    await p.keyboard.press("F11")
    await p.wait_for_timeout(150)
    verifie([m for m in t.f.recus if m["type"] != "stats"] == [dict(type="plein_ecran", on=True)] and await p.text_content("#fs") == "Quitter le plein écran", "F11 : plein écran demandé à l'appli, pas envoyé au jeu", t.f.recus)
    await t.f.tx(type="plein_ecran", on=False)
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#fs") == "Plein écran", "l'appli sort du plein écran toute seule : le bouton suit")
    # clavier coupé par l'invité, puis par l'hôte
    await p.evaluate("$('k').click()")
    t.f.recus.clear()
    await p.keyboard.press("KeyB")
    await p.wait_for_timeout(60)
    verifie(await p.text_content("#k") == "Clavier coupé" and not t.entrees(), "l'invité peut couper son clavier")
    await t.f.tx(type="kbm", on=False)
    await p.wait_for_timeout(60)
    verifie(await p.is_disabled("#k"), "l'hôte retire l'autorisation")
    verifie(not t.erreurs, "aucune erreur dans la console", t.erreurs)
    await p.context.close()
    # manette
    p = await t.page(lambda f: setattr(f, "monte", False), script=MANETTE)
    await t.rejoint(p)
    await p.wait_for_selector("body.in-room")
    await p.wait_for_timeout(1200)
    await p.evaluate("pad()")
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#wait .pt") == "Manette - Sam", "manette branchée")
    await p.evaluate("pad([0,7],[.5,-1,.02,0])")
    await p.wait_for_timeout(100)
    g = [e for e in t.entrees() if e["t"] == "g"]
    verifie(len(g) == 2 and g[-1] == {"t": "g", "b": 129, "l": [0, 1], "a": [.5, -1, 0, 0]}, "manette envoyée seulement quand elle change", g[-1:])
    verifie(await p.evaluate("[...document.querySelectorAll('#pad .k.d')].map(e=>e.dataset.b).sort().join()") == "0,7", "les boutons s'allument sur le dessin")
    await t.photo(p, "attente_manette", tailles=TAILLES[:1])
    await p.evaluate("P=null")
    await p.wait_for_timeout(100)
    verifie(t.entrees()[-1] == {"t": "gx"} and await p.text_content("#wait .pt") == "Manette débranchée", "manette débranchée")
    await p.context.close()


async def hote(t):
    p = await t.page(lambda f: setattr(f, "ecrans", 2))
    await p.click("#creer")
    await p.wait_for_selector("body.hote")
    verifie(await p.text_content("#code") == "K7RM42XT", "canapé créé, le code s'affiche")
    await p.wait_for_timeout(300)
    verifie([m for m in t.f.recus if m["type"] in ("fps", "max")] == [dict(type="fps", v=60), dict(type="max", res=1440)], "réglages envoyés à l'appli")
    await p.wait_for_timeout(1900)
    verifie(await p.evaluate("SH.map(s=>s.querySelector('b').lastChild.data).join()") == "Maxime le grand,Sam,Toi,Léa,Zoé", "chacun à sa place")
    verifie(await p.text_content("#app .seat:nth-child(3) .st") == "Attend l'image", "sans image : « Attend l'image »")
    verifie(await p.is_visible("#secr") and await p.locator("#secr label").count() == 2, "deux écrans : on peut choisir")
    await p.click("#secr label:nth-of-type(2)")
    await p.click("#screen")
    await p.wait_for_selector("body.on")
    verifie(dict(type="ecran", on=True, id="b") in t.f.recus, "partage direct de l'écran choisi")
    await p.wait_for_timeout(1500)
    c = await p.evaluate("[...pv.getImageData(240,135,1,1).data]")
    verifie(await p.evaluate("$('pv').width") == 480 and c[3] == 255, "l'aperçu arrive sur la télé", c)
    verifie(max(await p.evaluate("[...amb.getImageData(16,9,1,1).data].slice(0,3)")) > 0, "la télé éclaire le salon")
    s = await p.evaluate("SH.map(s=>[...s.querySelectorAll('.st,.li')].map(e=>e.textContent).join(' | '))")
    verifie(s[1] == "1080p à 60 fps | 8 ms, direct" and s[0] == "720p à 58 fps | 61 ms, relais" and s[4] == "1080p à 41 fps | 118 ms, connexion limite", "état de chaque invité", s)
    verifie(await p.evaluate("SH.map(s=>s.querySelector('.pad')?.textContent||'').join()") == "Pas de manette,Manette - Sam,,Manette - Léa,Manette - Zoé", "manettes")
    await p.click("#app .seat:nth-child(3) .sw")
    await p.wait_for_timeout(100)
    verifie(t.f.recus[-1] == dict(type="kbm", id=1, on=True), "clavier et souris autorisés pour Sam seulement")
    await p.click("#audio")
    await p.wait_for_timeout(400)
    verifie(dict(type="son", on=True, source="tout") in t.f.recus and await p.text_content("#sa") == "Tes potes entendent tout sauf Discord.", "son : tout sauf Discord")
    await p.select_option("#src", "4242")
    await p.wait_for_timeout(400)
    verifie(dict(type="son", on=True, source=4242) in t.f.recus and await p.text_content("#sa") == "Tes potes entendent Rocket League.", "son : un seul programme")
    await p.click("#audio")
    await p.wait_for_timeout(300)
    verifie(await p.text_content("#audio") == "Ajouter le son du jeu", "son coupé")
    await t.f.tx(type="son", on=False, erreur="Ce programme n'a plus de son.")
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#sa") == "Ce programme n'a plus de son.", "erreur de son affichée")
    await p.click("#sfps label:nth-of-type(1)")
    await p.click("#sres label:nth-of-type(2)")
    await p.wait_for_timeout(100)
    verifie(t.f.recus[-2:] == [dict(type="fps", v=30), dict(type="max", res=1080)], "images/s et image max")
    await p.click("#copy")
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#copy") == "Invitation copiée", "invitation copiée")
    await p.click("#app .seat:nth-child(6) .act .btn")
    await p.wait_for_timeout(200)
    verifie(dict(type="virer", id=4) in t.f.recus and not await p.evaluate("SH[4].classList.contains('in')"), "Virer")
    await p.click("#cut")
    await p.wait_for_timeout(200)
    verifie(not await p.evaluate("B.contains('on')") and await p.is_visible("#screen"), "écran coupé")
    await t.f.tx(type="ecran", on=False, erreur="La carte graphique ne répond pas.")
    await p.wait_for_timeout(100)
    verifie(await p.text_content("#sv") == "La carte graphique ne répond pas.", "erreur d'écran affichée")
    await t.photo(p, "hote_erreur", tailles=TAILLES[:1])
    await p.click("#app .moi .btn")
    verifie(await p.evaluate("B.contains('hote')"), "Quitter avec des potes : demande confirmation")
    await p.click("#app .moi .btn")
    await p.wait_for_timeout(500)
    verifie(t.f.recus[-1] == dict(type="quitter") and await p.is_visible("#join") and not await p.evaluate("V.size"), "retour à l'accueil")
    await p.click("#creer")
    await p.wait_for_selector("body.hote")
    verifie(await p.evaluate("coche('fps')+'/'+coche('res')") == "30/1080", "réglages gardés, on peut recréer")
    t.f.arrete()
    t.f.presse = faux.INVITATION
    await t.f.tx(type="erreur", texte="Le réseau s'est arrêté. Recrée le canapé.")
    await t.f.accueil()
    await p.wait_for_timeout(500)
    verifie(await p.is_visible("#join") and "réseau s'est arrêté" in await p.text_content("#msg"), "session finie toute seule : accueil avec la raison")
    verifie(await p.input_value("#c") == "", "sa propre invitation, restée dans le presse-papiers, n'est pas proposée")
    verifie(not t.erreurs, "aucune erreur dans la console", t.erreurs)
    await p.context.close()


async def captures(t):
    p = await t.page()
    await t.photo(p, "accueil")
    await p.context.close()
    p = await t.page(lambda f: setattr(f, "presse", faux.INVITATION), script="localStorage.pseudo='Sam'")
    await t.photo(p, "accueil_invitation")
    await p.keyboard.press("Enter")
    await p.wait_for_selector("body.in-room")
    for i in range(4):  # le saut de la tête
        await p.screenshot(path=SORTIE / f"saut_{i}.png")
        await p.wait_for_timeout(120)
    await p.context.close()
    p = await t.page(lambda f: setattr(f, "monte", False))
    await t.rejoint(p)
    await p.wait_for_selector("body.in-room")
    await p.wait_for_timeout(1200)
    await t.photo(p, "attente")
    t.f.gens += [dict(id=20, nom="Léa", place=3), dict(id=21, nom="Maxime le grand", place=0), dict(id=22, nom="Zoé", place=4)]
    await t.f.roster()
    await t.photo(p, "attente4")
    await t.f.image(True)
    await p.wait_for_selector("body.live")
    await t.photo(p, "video", "peek()")
    await t.f.tx(type="kbm", on=True)
    await p.wait_for_timeout(4500)
    await t.photo(p, "video_nue", tailles=TAILLES[1:2])
    await p.context.close()
    for n in (1, 2):
        p = await t.page(lambda f: (setattr(f, "ecrans", n), setattr(f, "monte", n == 1)))
        await p.click("#creer")
        await p.wait_for_selector("body.hote")
        await p.wait_for_timeout(1000)
        if n == 2:
            await t.photo(p, "hote_vide")
        else:
            await p.wait_for_timeout(2500)
            await p.click("#screen")
            await p.click("#audio")
            await p.wait_for_timeout(1500)
            await t.photo(p, "hote_plein")
            await t.photo(p, "hote_etroit", tailles=[(980, 760), (760, 560)])
        await p.context.close()


# un décodeur qui fait des siennes : `fige` avale tout, `lent` met 60 ms par image
CAPRICE = """{const V=VideoDecoder;window.VideoDecoder=class extends V{constructor(o){let q=Promise.resolve();super({error:o.error,output:f=>{if(window.fige)return f.close();if(window.lent){q=q.then(()=>new Promise(r=>setTimeout(r,60))).then(()=>o.output(f));return}o.output(f)}})}static isConfigSupported(c){return V.isConfigSupported(c)}}}"""


async def secours(t):
    p = await t.en_jeu(script=CAPRICE)
    await p.wait_for_timeout(1000)
    await p.evaluate("window.fige=1")
    await p.wait_for_timeout(300)
    await p.evaluate("setTimeout(()=>window.fige=0,1000)")
    await p.wait_for_timeout(2500)
    m = await mesure(p, 1)
    verifie(m["fps"] >= 50 and await p.evaluate("M.pannes+M.reprises") >= 1, "décodeur figé sans rien dire : remplacé tout seul", m)
    t.f.recus.clear()
    await p.evaluate("window.lent=1")
    await p.wait_for_timeout(6000)
    n, mx = await p.evaluate("M.reprises"), await p.evaluate("vol.size")
    w = [m for m in t.f.recus if m["type"] == "want"]
    verifie(n >= 2 and mx <= 20, "décodeur trop lent : on repart sur une image clé, la file ne grandit pas", f"{n} reprises, {mx} en attente")
    verifie(w and 3 not in w[-1]["codecs"] and 1 in w[-1]["codecs"], "et le codec qui coince est retiré de la demande", w[-1:])
    await p.context.close()
    # un PC sans décodage matériel
    b, t.b = t.b, await t.pw.chromium.launch(channel="chrome", headless=True, args=["--disable-accelerated-video-decode"])
    p = await t.en_jeu()
    await p.wait_for_timeout(1000)
    m = await mesure(p, 3)
    verifie(t.f.want["codecs"] == [1] and m["codec"] == "H264" and m["fps"] >= 50, "PC sans décodage matériel : H264 seulement, sur le processeur", f"{t.f.want} {m} pannes {await p.evaluate('M.pannes')}")
    await t.b.close()
    t.b = b


async def replis(t):
    p = await t.page(lambda f: setattr(f, "monte", False), reduced_motion="reduce")
    await t.rejoint(p)
    await p.wait_for_selector("body.in-room")
    verifie(await p.evaluate("SI[1].classList.contains('in')&&!SI[1].querySelector('.head').getAnimations().length"), "mouvements réduits : pas de saut, mais la place est prise")
    await p.context.close()
    p = await t.page(forced_colors="none", contrast="more")
    verifie(await p.evaluate("getComputedStyle($('f')).backdropFilter") == "none", "contraste fort : verre opaque")
    await t.photo(p, "accueil_opaque", tailles=TAILLES[:1])
    await p.context.close()
    p = await t.page()
    await (await p.context.new_cdp_session(p)).send("Emulation.setEmulatedMedia", dict(features=[dict(name="prefers-reduced-transparency", value="reduce")]))
    verifie(await p.evaluate("getComputedStyle($('f')).backdropFilter") == "none", "transparence réduite : verre opaque aussi")
    await p.context.close()
    p = await t.page(lambda f: setattr(f, "manettes", "le driver ViGEmBus ne répond pas. Installe-le puis relance Canapé."))
    await p.click("#creer")
    await p.wait_for_timeout(2500)
    verifie("ViGEmBus" in await p.text_content("#net") and await p.text_content("#app .seat:nth-child(2) .pad") == "Manettes indisponibles", "manettes indisponibles : c'est écrit")
    await t.f.tx(type="erreur", texte="Discord a repris la main sur le son.")
    await t.photo(p, "hote_message", tailles=TAILLES[:1])
    await p.context.close()


async def main():
    t = Banc()
    faux.tout_prepare()
    s = await faux.ouvre(faux.serveur(t.nouveau), PORT)
    choix = sys.argv[1:] or ["accueil", "invite", "video", "tenue", "son", "entrees", "hote", "secours", "replis", "captures"]
    async with async_playwright() as pw:
        t.pw = pw
        t.b = await pw.chromium.launch(channel="chrome", headless=True)
        cdp = await t.b.new_browser_cdp_session()  # si une page plante, savoir pourquoi
        cdp.on("Target.targetCrashed", lambda e: print("  PLANTAGE", e.get("status"), e.get("errorCode"), flush=True))
        await cdp.send("Target.setDiscoverTargets", dict(discover=True))
        for n in choix:
            print(n, flush=True)
            try:
                await globals()[n](t)
            except Exception as e:
                verifie(False, f"{n} s'est arrêté", f"{type(e).__name__}: {str(e)[:600]} | {getattr(t, 'erreurs', '')}")
        await t.b.close()
    await s.cleanup()
    print("TOUT EST BON" if not rates else f"{len(rates)} raté(s) : {rates}")


asyncio.run(main())
