"""Potes enregistres et mise a jour, avec de vraies copies de l'appli, chacune dans son dossier.
La 2e partie passe par les services publics d'iroh : c'est comme ca qu'un pote retrouve un canape. usage : py -3 potes.py"""
import os, shutil, subprocess, sys, asyncio
ICI = os.path.dirname(os.path.abspath(__file__))
os.environ["CANAPE_ECOUTE"] = "127.0.0.1"  # pas de question du pare-feu pendant l'essai
sys.argv = ["bout.py", "release", "3"]
exec(compile(open(os.path.join(ICI, "bout.py"), encoding="utf-8").read().replace("asyncio.run(main())", "").replace('"--local", ', ""), "bout.py", "exec"))
T = os.path.join(ICI, "..", "tmp", "potes")
CLE = os.path.join(os.path.expanduser("~"), ".canape-signature", "cle")
SIGNE = os.path.join(ICI, "..", "target", "debug", "examples", "signe.exe")
shutil.rmtree(T, ignore_errors=True)
VIEUX, NEUF = os.path.join(T, "invite", "Canape.exe"), os.path.join(T, "hote", "Canape.exe")
for d, v, f in (("invite", "0.2.0", VIEUX), ("hote", "0.2.1", NEUF)):
    os.makedirs(os.path.dirname(f)); subprocess.run([SIGNE, CLE, EXE, v, f], check=True, stdout=subprocess.DEVNULL)
_popen = subprocess.Popen


def lance(qui, *a):
    """Une appli avec son programme et son carnet a elle."""
    x = Appli(qui, *a)
    d = os.path.join(T, qui)
    def p(cmd, **k): return _popen([os.path.join(d, "Canape.exe"), *cmd[1:]], env={**os.environ, "CANAPE_DOSSIER": d}, **k)
    x.lanceur = p
    return x


class Ouvre:
    def __init__(self, x): self.x = x
    async def __aenter__(self):
        subprocess.Popen = self.x.lanceur
        try: return await self.x.__aenter__()
        finally: subprocess.Popen = _popen
    async def __aexit__(self, *a): return await self.x.__aexit__(*a)


async def m():
    async with Ouvre(lance("hote", "--mire")) as h, Ouvre(lance("invite")) as a:
        await h.dit("creer", nom="Max"); i = await h.attend("hote", delai=12)
        verifie("personne d'enregistre au debut", i["amis"] == [] and (await a.attend("accueil"))["canapes"] == [])
        await a.dit("rejoindre", invitation=i["invitation"], nom="Lina")
        v = await h.attend("viewer", delai=25)
        verifie("entre avec le code, pas encore enregistree", v and not v["ami"] and v["enregistrable"], v)
        verifie("mise a jour annoncee", (await a.attend("maj") or {}).get("version") == "0.2.1", await a.attend("maj"))
        await h.dit("ami", id=v["id"], on=True)
        verifie("l'hote l'enregistre", await h.attend("amis", lambda m: [x["nom"] for x in m["amis"]] == ["Lina"]))
        verifie("elle est prevenue", await a.attend("ami", lambda m: m["on"] and m["nom"] == "Max"))
    ancien = i["invitation"]
    async with Ouvre(lance("hote", "--mire")) as h, Ouvre(lance("invite")) as a:
        l = (await a.attend("accueil"))["canapes"]
        verifie("le canape de Max est dans sa liste", [c["nom"] for c in l] == ["Max"], l)
        await h.dit("creer", nom="Max"); i = await h.attend("hote", delai=12)
        verifie("nouvelle partie, nouveau code", i["invitation"] != ancien and [x["nom"] for x in i["amis"]] == ["Lina"])
        t = time.perf_counter()
        await a.dit("rejoindre", canape=l[0]["qui"], nom="Lina B")
        v = await h.attend("viewer", delai=25)
        verifie("elle revient sans code", v and v["ami"], "%.1f s" % (time.perf_counter() - t))
        # la mise a jour pendant que l'image tourne
        await a.dit("want", res=720, fps=60, codecs=[1]); await h.dit("ecran", on=True); await asyncio.sleep(3)
        t = time.perf_counter(); await a.dit("maj"); await asyncio.sleep(5)
        r = (await mesure([a], 5))[0]
        verifie("l'image continue pendant le telechargement", r["fps"] > 50, r)
        verifie("mise a jour installee", await a.attend("maj", lambda m: m["etat"] == "pret", 60), "%.0f s" % (time.perf_counter() - t))
        verifie("meme programme que l'hote", open(VIEUX, "rb").read() == open(NEUF, "rb").read())
    async with Ouvre(lance("hote", "--mire")) as h, Ouvre(lance("invite", "--apres", "1")) as a:
        x = await a.attend("accueil")
        verifie("la nouvelle version s'ouvre", x["version"] == "0.2.1" and x["derniere"], x["version"])
        verifie("l'ancienne est effacee", sorted(f for f in os.listdir(os.path.join(T, "invite"))) == ["Canape.exe", "carnet.json"], os.listdir(os.path.join(T, "invite")))
        await h.dit("creer", nom="Max"); i = await h.attend("hote", delai=12)
        await h.dit("oublie", qui=i["amis"][0]["qui"]); await h.attend("amis", lambda m: m["amis"] == [])
        await a.dit("rejoindre", canape=x["canapes"][0]["qui"], nom="Lina")
        verifie("oubliee : elle ne rentre plus sans code", await a.attend("refus", delai=25), await a.attend("refus"))
        await a.dit("rejoindre", invitation=i["invitation"], nom="Lina")
        verifie("mais avec l'invitation, oui", await a.attend("entre", delai=25))
        verifie("a jour : rien a proposer", not await a.attend("maj", delai=1))
    # un hote dont le programme n'est pas signe ne propose rien
    print("\n%d verifications, %d ratees : %s" % (len(bilan), sum(not o for _, o in bilan), [n for n, o in bilan if not o]))
asyncio.run(m())
