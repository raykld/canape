"""Fermer les applis avant de rejoindre, sur de fausses applis « canape-test… » (avec --local, Canape ne voit qu'elles : rien d'autre ne risque rien).
usage : py -3 menage.py [release|debug] ; captures dans tmp/menage"""
import asyncio, os, shutil, subprocess, sys
import psutil
from playwright.async_api import async_playwright
sys.stdout.reconfigure(encoding="utf-8")
ICI = os.path.dirname(os.path.abspath(__file__)); D = os.path.abspath(os.path.join(ICI, "..", "tmp", "menage")); os.makedirs(D, exist_ok=True)
EXE = os.path.join(ICI, "..", "target", sys.argv[1] if len(sys.argv) > 1 else "release", "canape.exe")
CS = r'''
using System; using System.Windows.Forms; using System.Runtime.InteropServices; using System.Threading;
static class P {
 [DllImport("advapi32.dll", CharSet=CharSet.Unicode)] static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(string s, int r, out IntPtr d, IntPtr n);
 [DllImport("advapi32.dll")] static extern bool SetKernelObjectSecurity(IntPtr h, int i, IntPtr d);
 [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
 [STAThread] static void Main() {
  string n = System.IO.Path.GetFileNameWithoutExtension(Application.ExecutablePath);
  if (n.EndsWith("protegee")) { IntPtr d; ConvertStringSecurityDescriptorToSecurityDescriptorW("D:(D;;0x1;;;WD)(A;;0x101000;;;WD)", 1, out d, IntPtr.Zero); SetKernelObjectSecurity(GetCurrentProcess(), 4, d); }
  if (n.EndsWith("cachee")) { var b = new byte[60 << 20]; for (int i = 0; i < b.Length; i += 4096) b[i] = 1; var fin = DateTime.Now.AddMinutes(3); while (DateTime.Now < fin) { Thread.Sleep(200); b[0]++; } return; }
  var f = new Form { Text = n, Width = 260, Height = 120, StartPosition = FormStartPosition.Manual, Left = 0, Top = 0, WindowState = FormWindowState.Minimized };
  if (!n.EndsWith("normale")) f.FormClosing += (o, e) => { e.Cancel = true; };
  f.FormClosed += (o, e) => System.IO.File.WriteAllText(Application.ExecutablePath + ".poli", "");
  var t = new System.Windows.Forms.Timer { Interval = 180000 }; t.Tick += (o, e) => Environment.Exit(0); t.Start(); Application.Run(f);
 } }'''
bilan = []


async def attend(p, js, s=8):  # (la page interdit eval, donc pas de wait_for_function)
    for _ in range(int(s * 20)):
        if await p.evaluate(js): return True
        await asyncio.sleep(.05)
    return False


def verifie(nom, ok, d=""):
    bilan.append(ok); print(("OK    " if ok else "RATE  ") + nom + (f"   [{d}]" if d != "" else ""), flush=True)


def appli(*a):
    p = subprocess.Popen([EXE, "--sans-fenetre", "--local", *a], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    return p, p.stdout.readline().strip()


def la(): return sorted(x.info["name"][12:-4] for x in psutil.process_iter(["name"]) if x.info["name"].startswith("canape-test"))


async def main():
    base = os.path.join(D, "canape-test-normale.exe")
    if not os.path.exists(base):
        open(os.path.join(D, "f.cs"), "w", encoding="utf-8").write(CS)
        r = subprocess.run([r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe", "/nologo", "/target:winexe", "/out:" + base, os.path.join(D, "f.cs")], capture_output=True, text=True); assert r.returncode == 0, r.stdout
    noms = ["normale", "tetue", "cachee", "protegee"]
    for n in noms[1:]: shutil.copy(base, os.path.join(D, f"canape-test-{n}.exe"))
    if os.path.exists(base + ".poli"): os.remove(base + ".poli")
    fausses = []
    lance = lambda *l: fausses.extend(subprocess.Popen([os.path.join(D, f"canape-test-{n}.exe")]) for n in l)
    (h, uh), (g, ug) = ps = [appli("--mire"), appli()]
    avant = {x.pid for x in psutil.process_iter()}
    async with async_playwright() as pw:
        b = await pw.chromium.launch(channel="chrome", args=["--mute-audio"])
        try:
            q = await b.new_page(); await q.goto(uh); await q.click("#creer")
            while len(await q.evaluate("document.getElementById('code').textContent")) != 8: await asyncio.sleep(.05)
            await q.click("#screen"); inv = await q.evaluate("info.invitation")
            fautes = []
            async def neuve():
                p = await (await b.new_context(viewport=dict(width=1280, height=720))).new_page(); p.on("pageerror", lambda e: fautes.append(str(e)))
                await p.goto(ug); await p.wait_for_timeout(700); await p.fill("#n", "Lyceen"); await p.fill("#c", inv); return p
            async def live(p, s=12):
                return await attend(p, "document.body.classList.contains('live')", s)
            ouvert = "document.getElementById('menage').matches(':popover-open')"

            p = await neuve(); await p.click("#go")
            verifie("rien a fermer : il entre direct", await live(p) and not await p.evaluate(ouvert)); await p.context.close(); await asyncio.sleep(1)

            lance(*noms); await asyncio.sleep(2)
            p = await neuve(); await p.click("#go"); await attend(p, ouvert)
            l = await p.evaluate("[...document.querySelectorAll('#menage li')].map(e=>e.innerText.replace(/\\s+/g,' ').trim())")
            verifie("la fenetre montre les quatre, et rien d'autre", len(l) == 4 and await p.evaluate("coches().length") == 4, l)
            verifie("rien n'est ferme avant le clic", la() == sorted(noms)); await p.wait_for_timeout(300); await p.screenshot(path=D + "/fenetre.png")
            await p.keyboard.press("Escape"); await asyncio.sleep(1)
            verifie("Echap annule tout", la() == sorted(noms) and not await p.evaluate("document.body.classList.contains('in-room')||!!essai"))
            await p.click("#go"); await attend(p, ouvert); await p.click("#menage .non")
            verifie("sans rien fermer : il entre, tout reste", await live(p) and la() == sorted(noms)); await p.context.close(); await asyncio.sleep(1)

            p = await neuve(); await p.click("#go"); await attend(p, ouvert)
            await p.locator("#menage li", has_text="cachee").locator("input").uncheck()
            verifie("le bouton suit les coches", "3" in await p.inner_text("#menage .oui"), await p.inner_text("#menage .oui"))
            await p.click("#menage .oui"); await p.wait_for_timeout(400); await p.screenshot(path=D + "/cours.png"); ok = await live(p, 15)
            verifie("les autres sont fermees, la decochee et la protegee restent", ok and la() == ["cachee", "protegee"], la())
            verifie("la normale a pu se fermer proprement", os.path.exists(base + ".poli"))
            await attend(p, "document.getElementById('toast').textContent.includes('protege')", 5)
            verifie("il sait ce qui est reste ouvert", "protegee" in (t := await p.inner_text("#toast")) and "cachee" not in t, t); await p.screenshot(path=D + "/reste.png"); await p.context.close(); await asyncio.sleep(1)

            p = await neuve(); await p.click("#go"); await attend(p, ouvert); await p.click("#menage .oui")
            verifie("tout fermer : la cachee aussi", await live(p, 15) and la() == ["protegee"], la()); await p.context.close(); await asyncio.sleep(1)

            # l'hote ne peut pas le demander, et un chemin invente ne ferme rien
            lance("tetue"); await asyncio.sleep(1); p = await neuve()
            await p.evaluate("tx({type:'ferme',cles:['c:\\\\windows\\\\explorer.exe','n importe quoi']})"); await asyncio.sleep(1.5)
            verifie("un chemin hors liste ne ferme rien", "tetue" in la() and any(x.info["name"] == "explorer.exe" for x in psutil.process_iter(["name"])))
            verifie("aucune erreur", not fautes, fautes)
        finally:
            await b.close()
            for f in fausses: 
                try: f.kill()
                except PermissionError: pass
            for x, _ in ps:
                x.stdin.close()
                try: x.wait(5)
                except subprocess.TimeoutExpired: x.kill()
    print(len(bilan), "verifications,", bilan.count(False), "ratees"); sys.exit(False in bilan)

asyncio.run(main())
