"""Un pote web derriere une petite connexion (un tuyau de N Mb/s, 150 ms de file), et un pote sur l'appli a cote.
Il ne doit plus geler passe le demarrage, et ne doit pas abimer l'image de l'autre. usage : py -3 lent.py [Mb/s] [release|debug]"""
import sys,asyncio,os,re,time,random
MBPS=float((sys.argv+["6"])[1]); PERTE=float(os.environ.get("PERTE",0)); sys.argv=["x",(sys.argv+["",""])[2] or "release"]
ICI=os.path.dirname(os.path.abspath(__file__)); __file__=ICI+"/bout.py"
exec(open(ICI+"/bout.py",encoding="utf-8").read().split("\nasync def main()")[0])
from playwright.async_api import async_playwright
class Tuyau(asyncio.DatagramProtocol):
    def __init__(s): s.hote=None; s.nav=None; s.libre=0; s.perdus=0; s.passes=0
    def connection_made(s,t): s.t=t
    def error_received(s,e): pass
    def datagram_received(s,d,de):
        t=time.perf_counter(); b=asyncio.get_running_loop()
        if de==s.hote:
            if not s.nav: return
            if random.random()<PERTE: s.perdus+=1; return
            s.libre=max(s.libre,t)
            if s.libre-t>.15: s.perdus+=1; return
            s.libre+=len(d)*8/MBPS/1e6; s.passes+=1
            b.call_later(s.libre-t+.01, s.t.sendto, d, s.nav)
        elif s.hote: s.nav=de; b.call_later(.01, s.t.sendto, d, s.hote)
T="""{const F=fetch;window.fetch=(u,o)=>{if(o){const b=JSON.parse(o.body);b.sdp=b.sdp.split('\\r\\n').filter(l=>!l.startsWith('a=candidate')).join('\\r\\n');o.body=JSON.stringify(b)}return F(u,o)};
const P=RTCPeerConnection.prototype,S=P.setRemoteDescription;P.setRemoteDescription=async function(d){window.SDP=d.sdp;while(!window.PORT)await new Promise(r=>setTimeout(r,20));let fait=0;
d={type:d.type,sdp:d.sdp.split('\\r\\n').filter(l=>!l.startsWith('a=candidate')||l.includes('typ host')&&!l.split(' ')[4].includes(':')).map(l=>l.startsWith('a=candidate')?l.replace(/(udp \\d+) \\S+ \\d+/i,'$1 127.0.0.1 '+PORT):l).join('\\r\\n')};return S.call(this,d)}}"""
async def main():
    async with Appli("hote","--mire") as h, Appli("appli") as a, async_playwright() as pw:
        _,tu=await asyncio.get_running_loop().create_datagram_endpoint(Tuyau,local_addr=("0.0.0.0",0))
        port=tu.t.get_extra_info("sockname")[1]
        nav=await pw.chromium.launch(channel="chrome",args=["--allow-loopback-in-peer-connection","--mute-audio"])
        await h.dit("creer"); inv=(await h.attend("hote"))["invitation"]; await h.dit("ecran",on=True); await h.dit("web",on=True)
        await a.dit("rejoindre",invitation=inv,nom="Appli"); await a.attend("entre"); await a.dit("want",res=1080,codecs=[1])
        w=await h.attend("web",lambda m:m["etat"]!="cours")
        c=await nav.new_context(viewport={"width":1920,"height":1080}); p=await c.new_page()
        await p.add_init_script(T); await p.goto(w["lien"]); await asyncio.sleep(.5); await p.fill("#n","W"); await p.click("#go")
        while not (s:=await p.evaluate("window.SDP")): await asyncio.sleep(.02)
        m=re.search(r"udp \d+ (\d+\.\d+\.\d+\.\d+) (\d+) typ host",s,re.I); tu.hote=(m[1],int(m[2])); await p.evaluate("PORT=%d"%port)
        R=[]
        for i in range(4):
            await asyncio.sleep(5)
            r=await p.evaluate("""async()=>{let r={};(await canapeWeb().pc.getStats()).forEach(x=>{if(x.type==='inbound-rtp'&&x.kind==='video')r={h:x.frameHeight,fps:x.framesPerSecond,gel:x.freezeCount,duree:x.totalFreezesDuration,cles:x.keyFramesDecoded,pertes:x.packetsLost,nack:x.nackCount}});return{...r,ping:document.getElementById('s').textContent.split('ping')[1]}}""")
            v=[(m["id"]>9,m["h"],m["fps"],round(m["mbps"],1),m["rtt"],m["sature"]) for m in h.msgs if m["type"]=="viewer-info"][-2:]
            print("   ",r,v,"perdus",tu.perdus,flush=True); R.append((r,v))
        verifie("ca ne gele plus passe le demarrage", R[-1][0]["duree"]-R[0][0]["duree"]<1, [x[0]["duree"] for x in R])
        verifie("il garde au moins le 720p", R[-1][0]["h"]>=720, R[-1][0]["h"])
        verifie("l'autre garde sa qualite", all(x[3]>20 for x in R[-1][1] if not x[0]), R[-1][1])
        await nav.close()
asyncio.run(main())
rates=[n for n,ok in bilan if not ok]; print(len(bilan),"verifications,",len(rates),"ratees :",rates); sys.exit(bool(rates))
