"""Mode normal (services publics d'iroh), hote et invite sur ce PC, image = mire."""
import asyncio, os
os.environ["CANAPE_ECOUTE"] = "127.0.0.1"  # pas de question du pare-feu pendant l'essai
import sys; sys.argv = ["bout.py", "release", "3"]
src = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "bout.py"), encoding="utf-8").read().replace("asyncio.run(main())", "").replace('"--local", ', "")
exec(compile(src, "bout.py", "exec"))
async def m():
    t = time.perf_counter()
    async with Appli("hote", "--mire") as h, Appli("pote") as a:
        await h.dit("creer"); i = await h.attend("hote", delai=12)
        verifie("canape cree en mode internet", i, "%.1f s" % (time.perf_counter() - t)); t = time.perf_counter()
        await a.dit("rejoindre", invitation=i["invitation"], nom="Pote")
        verifie("pote entre", await a.attend("entre", delai=25), "%.1f s" % (time.perf_counter() - t))
        await a.dit("want", res=1080, fps=60, codecs=[1]); await h.dit("ecran", on=True); await asyncio.sleep(8)
        r = (await mesure([a], 3))[0]; verifie("image", r["fps"] > 50, r)
        print((h.msgs[-1]))
asyncio.run(m())
