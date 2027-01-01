"""Le PC de la Region (Unowhy Y13 de 2024 : Pentium N6000, 4 petits coeurs, 8 Go, ecran 1080p) simule : l'appli et sa page tournent
seulement sur les 4 coeurs economes du i7-12700KF (logiques 16 a 19), page freinee 2 fois, sans AV1. usage : py -3 region.py [exe] [sans-carte] [web]
Limite : avec la carte, c'est la RTX qui decode, pas la petite puce du Y13 ; « sans-carte » est le pire cas, tout au processeur."""
import asyncio, os, subprocess, sys, time
import psutil
from playwright.async_api import async_playwright
sys.stdout.reconfigure(encoding="utf-8")
ICI = os.path.dirname(os.path.abspath(__file__))
EXE = sys.argv[1] if len(sys.argv) > 1 and sys.argv[1] != "-" else os.path.join(ICI, "..", "target", "release", "canape.exe")
SANS, WEB = "sans-carte" in sys.argv, "web" in sys.argv
PETITS = [16, 17, 18, 19]

def appli(*a):
    p = subprocess.Popen([EXE, "--sans-fenetre", "--local", *a], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    return p, p.stdout.readline().strip()

def chromes(avant): return [x for x in psutil.process_iter(["name"]) if x.info["name"] == "chrome.exe" and x.pid not in avant]
def temps(l): return sum(sum(x.cpu_times()[:2]) for x in l if x.is_running())

async def main():
    (h, uh), (g, ug) = ps = [appli("--mire"), appli()]
    psutil.Process(g.pid).cpu_affinity(PETITS)
    avant = {x.pid for x in psutil.process_iter(["name"]) if x.info["name"] == "chrome.exe"}
    async with async_playwright() as pw:
        try:
            a = ["--autoplay-policy=no-user-gesture-required", "--mute-audio", "--allow-loopback-in-peer-connection"] + (["--disable-gpu"] if SANS else [])
            b = await pw.chromium.launch(channel="chrome", args=a)
            p = await (await b.new_context(viewport=dict(width=1280, height=720), device_scale_factor=1.5)).new_page()
            for x in chromes(avant): x.cpu_affinity(PETITS)
            petit = {x.pid for x in chromes(avant)}
            b2 = await pw.chromium.launch(channel="chrome"); q = await b2.new_page(); await q.goto(uh); await q.click("#creer")
            while len(await q.evaluate("document.getElementById('code').textContent")) != 8: await asyncio.sleep(.05)
            ou = ug
            if WEB:
                await q.evaluate("()=>{const o=lienWeb;lienWeb=m=>{o(m);if(m.lien)window.LIEN=m.lien}}"); await q.click("#web")
                while not (ou := await q.evaluate("window.LIEN||''")): await asyncio.sleep(.05)
            # CANVAS='{"willReadFrequently":true}' : essayer d'autres options d'affichage
            if (o := os.environ.get("CANVAS")): await p.add_init_script("{const g=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(t,a){return g.call(this,t,this.id==='v'?{...a,..." + o + "}:a)}}")
            t = time.time(); await p.goto(ou)
            await (await p.context.new_cdp_session(p)).send("Emulation.setCPUThrottlingRate", {"rate": 2})
            await p.evaluate("exclus.add(3)")
            await p.wait_for_timeout(300); page = time.time() - t
            await q.click("#screen")
            await p.fill("#n", "Lyceen"); 
            if not WEB: await p.fill("#c", await q.evaluate("info.invitation"))
            t = time.time(); await p.click("#go")
            while not await p.evaluate("document.body.classList.contains('live')") and time.time() - t < 12: await asyncio.sleep(.03)
            image = time.time() - t
            siens = [x for x in psutil.process_iter(["name"]) if x.pid in petit or x.pid == g.pid]
            for x in chromes(avant):  # ceux nes apres, chez lui
                if x.pid not in petit and x.ppid() in petit: x.cpu_affinity(PETITS); siens.append(x)
            await asyncio.sleep(8); c, t = temps(siens), time.time(); R = []
            for _ in range(8):
                await asyncio.sleep(1); R.append(await p.evaluate("[stat.fps,stat.retard_ms,stat.decode_ms,stat.codec,$('s').textContent,document.body.className]"))
            c = (temps(siens) - c) / (time.time() - t) / 4 * 100
            f = sorted(r[0] for r in R)
            mem = sum(x.memory_info().private for x in siens if x.is_running()) >> 20
            print(f"image au bout de {image:.1f} s ; {f[len(f)//2]} images/s (pire seconde {f[0]}) ; decodage {R[-1][2]} ms, decodage + affichage {R[-1][1]} ms ; processeur {c:.0f} % des 4 petits coeurs ; {mem} Mo ; codec {R[-1][3]} ; {R[-1][4]} ; {R[-1][5]}")
            await b.close(); await b2.close()
        finally:
            for x, _ in ps:
                x.stdin.close()
                try: x.wait(5)
                except subprocess.TimeoutExpired: x.kill()
asyncio.run(main())
