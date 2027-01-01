"""La manette tactile des telephones (Chrome en mode telephone, plusieurs doigts) jusqu'a la manette virtuelle vue par XInput.
usage : py -3 tactile.py [release|debug] ; captures dans tmp/tactile"""
import asyncio, os, sys
ICI = os.path.dirname(os.path.abspath(__file__)); __file__ = ICI + "/bout.py"
exec(open(ICI + "/bout.py", encoding="utf-8").read().split("\nasync def main()")[0])
from playwright.async_api import async_playwright
IMG = os.path.join(ICI, "..", "tmp", "tactile"); os.makedirs(IMG, exist_ok=True)
VRAIE = "navigator.getGamepads=()=>[{connected:true,mapping:'standard',axes:[0,0,0,0],buttons:Array.from({length:17},()=>({pressed:false,value:0}))}]"


async def main():
    async with Appli("hote", "--mire") as h, async_playwright() as pw:
        nav = await pw.chromium.launch(channel="chrome", args=["--allow-loopback-in-peer-connection", "--mute-audio"])
        await h.dit("creer"); await h.attend("hote"); await h.dit("ecran", on=True); await h.dit("web", on=True)
        lien = (await h.attend("web", lambda m: m["etat"] != "cours"))["lien"]
        for nom, w, ht in (("paysage", 852, 393), ("portrait", 393, 852), ("petit", 667, 375)):
            c = await nav.new_context(viewport=dict(width=w, height=ht), is_mobile=True, has_touch=True, device_scale_factor=2)
            p = await c.new_page(); fautes = []; p.on("pageerror", lambda e: fautes.append(str(e)))
            if nom == "petit": await p.add_init_script("delete Element.prototype.requestFullscreen;delete Element.prototype.webkitRequestFullscreen")
            await p.goto(lien); await asyncio.sleep(.6); await p.fill("#n", "Tel"); await p.tap("#go")
            for _ in range(100):
                if await p.evaluate("document.body.classList.contains('live')"): break
                await asyncio.sleep(.1)
            await asyncio.sleep(1.5); cdp = await c.new_cdp_session(p)
            async def ou(s, dx=0, dy=0):
                r = await p.evaluate("s=>{const r=document.querySelector(s).getBoundingClientRect();return[r.x+r.width/2,r.y+r.height/2,r.width]}", s)
                return r[0] + dx * r[2], r[1] + dy * r[2]
            async def doigts(genre, *pts):
                await cdp.send("Input.dispatchTouchEvent", dict(type=genre, touchPoints=[dict(x=x, y=y, id=i) for i, (x, y) in enumerate(pts)]))
            async def vu(d=.15):
                await asyncio.sleep(d); return next(iter(xinput().values()), None)
            for _ in range(40):
                if await vu(.1): break
            verifie(f"{nom} : manette branchee sans rien toucher", await vu() == (0, 0, 0, (0, 0, 0, 0)), await vu())
            # rien ne sort de l'ecran, rien ne se chevauche
            mal = await p.evaluate("""()=>{const l=[...document.querySelectorAll('#tac :is(.b,.man,.croix)')].map(e=>[e.className+e.textContent,e.getBoundingClientRect(),getComputedStyle(e).borderRadius]),o=[];
              for(const[n,r]of l)if(r.x<0||r.y<0||r.right>innerWidth||r.bottom>innerHeight)o.push('dehors '+n);
              for(let i=0;i<l.length;i++)for(let j=i+1;j<l.length;j++){const[a,r]=l[i],[b,s]=l[j];const dx=Math.min(r.right,s.right)-Math.max(r.x,s.x),dy=Math.min(r.bottom,s.bottom)-Math.max(r.y,s.y);
                const rond=Math.hypot(r.x+r.width/2-s.x-s.width/2,r.y+r.height/2-s.y-s.height/2)<(r.width+s.width)/2;if(dx>1&&dy>1&&rond)o.push(a+' sur '+b)}return o}""")
            verifie(f"{nom} : tout tient a l'ecran", not mal, mal)
            await p.evaluate("document.getElementById('bar').classList.remove('show')"); await asyncio.sleep(.5)
            await p.screenshot(path=f"{IMG}/{nom}.png")
            mg, a, b = await ou(".man.g"), await ou('[data-t="0"]'), await ou('[data-t="1"]')
            await doigts("touchStart", mg); loin = await ou(".man.g", .45, 0); await doigts("touchMove", loin)
            v = await vu(); verifie(f"{nom} : joystick gauche a fond", v and v[3][0] > 32000 and abs(v[3][1]) < 1500, v)
            await doigts("touchStart", loin, a); v = await vu(); verifie(f"{nom} : joystick et A en meme temps", v and v[0] == 0x1000 and v[3][0] > 32000, v)
            await doigts("touchMove", loin, b); v = await vu(); verifie(f"{nom} : le pouce glisse de A a B", v and v[0] == 0x2000, v)
            await doigts("touchEnd"); v = await vu(); verifie(f"{nom} : tout se relache", v == (0, 0, 0, (0, 0, 0, 0)), v)
            rate = []
            for t, bit in ((2, 0x4000), (3, 0x8000), (4, 0x100), (5, 0x200), (8, 0x20), (9, 0x10)):
                await doigts("touchStart", await ou(f'[data-t="{t}"]')); v = await vu(.1)
                if not v or v[0] != bit: rate.append((t, v))
                await doigts("touchEnd"); await asyncio.sleep(.08)
            await doigts("touchStart", await ou('[data-t="6"]'), await ou('[data-t="7"]')); v = await vu(.1)
            if not v or v[1:3] != (255, 255): rate.append(("gachettes", v))
            await doigts("touchEnd"); await asyncio.sleep(.08)
            await doigts("touchStart", await ou(".croix", .3, -.3)); v = await vu(.1)
            if not v or v[0] != 0x1 | 0x8: rate.append(("diagonale", v))
            await doigts("touchEnd"); await asyncio.sleep(.5)
            await doigts("touchStart", await ou(".man.d")); await doigts("touchEnd"); await asyncio.sleep(.06); await doigts("touchStart", await ou(".man.d")); v = await vu(.1)
            if not v or v[0] != 0x80: rate.append(("R3", v))
            await doigts("touchEnd")
            verifie(f"{nom} : tous les autres boutons", not rate, rate)
            if nom == "petit":
                await p.evaluate("peek()"); await asyncio.sleep(.9); await p.tap("#fs"); await asyncio.sleep(.4)
                t = await p.evaluate("document.getElementById('toast').textContent"); verifie("iPhone : plein ecran sans perdre les boutons", "accueil" in t, t)
            await p.evaluate("peek()"); await asyncio.sleep(.9); await p.tap("#btac"); await asyncio.sleep(.5)
            cache = await p.evaluate("getComputedStyle(document.getElementById('tac')).display"); verifie(f"{nom} : on peut la cacher", cache == "none" and not await vu(.6), cache)
            await p.evaluate("peek()"); await asyncio.sleep(.9); await p.tap("#btac"); await asyncio.sleep(.5)
            await p.evaluate(VRAIE); await asyncio.sleep(.8)
            cache = await p.evaluate("getComputedStyle(document.getElementById('tac')).display"); verifie(f"{nom} : une vraie manette la remplace", cache == "none" and await vu(), cache)
            verifie(f"{nom} : aucune erreur", not fautes, fautes); await c.close(); await asyncio.sleep(1)
        await nav.close()
    rates = [n for n, ok in bilan if not ok]; print(len(bilan), "verifications,", len(rates), "ratees :", rates); sys.exit(bool(rates))

asyncio.run(main())
