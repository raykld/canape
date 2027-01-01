'use strict';
// La page des potes sans Canape.exe. C'est la meme interface (app.js) ; ici on remplace juste son fil avec l'appli :
// au lieu du petit serveur local, une connexion WebRTC directe avec le PC de l'hote.
document.body.classList.add('web');
{const ecran=document.createElement('video'),son=document.createElement('audio');ecran.id='w';ecran.playsInline=ecran.muted=ecran.autoplay=son.autoplay=true;ecran.setAttribute('aria-hidden','true');document.getElementById('v').before(ecran,son);
const code=decodeURIComponent(location.hash.slice(1)).slice(0,40);
let pc=null,fil=null,vite=null,ui=null,n=0,etats=[],rappels=[],rang=0,recues=-1,pertes=0;window.canapeWeb=()=>({pc,ecran,son});
const dit=m=>{if(m.type==='vibre'&&montree())navigator.vibrate?.(m.g||m.p?1500:0);ui?.onmessage?.({data:JSON.stringify(m)})};
function coupe(){rang++;rappels.forEach(clearTimeout);rappels=[];etats=[];recues=-1;const p=pc;pc=fil=vite=null;if(p)setTimeout(()=>p.close(),150);ecran.srcObject=son.srcObject=null}
const perdu=t=>{if(!pc)return;const entre=document.body.classList.contains('in-room');coupe();dit({type:entre?'coupe':'refus',texte:t})};
async function rejoint(nom,invitation){if(!window.RTCPeerConnection||!RTCRtpReceiver.getCapabilities?.('video')?.codecs.some(c=>/h264/i.test(c.mimeType)))return setTimeout(()=>dit({type:'refus',texte:"Ce navigateur ne sait pas lire l'image. Essaie Chrome, Edge ou Safari."}));
 coupe();const moi=rang,bon=()=>moi===rang,c=(invitation.includes('#')?invitation.split('#').pop():invitation).trim();
 const p=pc=new RTCPeerConnection({iceServers:[{urls:['stun:stun.cloudflare.com:3478','stun:stun.l.google.com:19302']}]});
 const f=fil=p.createDataChannel('fil');vite=p.createDataChannel('vite',{ordered:false,maxRetransmits:0});
 f.onmessage=e=>bon()&&dit(JSON.parse(e.data));f.onclose=()=>bon()&&perdu("La connexion avec l'hôte s'est coupée.");
 for(const k of['video','audio'])p.addTransceiver(k,{direction:'recvonly'});
 p.ontrack=e=>{if(!bon())return;try{e.receiver.jitterBufferTarget=e.track.kind==='video'?0:20}catch{}const el=e.track.kind==='video'?ecran:son;el.srcObject=new MediaStream([e.track]);el.play().catch(()=>{});if(el===ecran)ecran.requestVideoFrameCallback?.(image)};
 p.onconnectionstatechange=()=>{if(bon()&&p.connectionState==='failed')perdu("Pas de connexion directe possible entre vous deux. Essaie un autre réseau, ou l'appli Canapé.")};
 try{await p.setLocalDescription();await new Promise(r=>{if(p.iceGatheringState==='complete')return r();p.onicegatheringstatechange=()=>p.iceGatheringState==='complete'&&r();setTimeout(r,1500)});if(!bon())return;
  const r=await fetch('offre',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({code:c,nom,sdp:p.localDescription.sdp})}),m=await r.json().catch(()=>({}));if(!bon())return;
  if(!r.ok){document.body.classList.remove('code-ok');return perdu(m.texte||"L'hôte ne répond plus. Demande-lui un nouveau lien.")}
  await p.setRemoteDescription({type:'answer',sdp:m.sdp});setTimeout(()=>{if(bon()&&f.readyState!=='open')perdu("Pas de connexion directe possible entre vous deux. Essaie un autre réseau, ou l'appli Canapé.")},15000)
 }catch(e){console.warn(e);if(bon())perdu("L'hôte ne répond plus. Demande-lui un nouveau lien.")}}
// la manette : tout de suite et sans attendre les paquets perdus, donc chaque envoi redit les derniers changements
function manette(e){n++;etats.push(e);if(etats.length>6)etats.shift();rappels.forEach(clearTimeout);const go=()=>{if(vite?.readyState==='open'&&vite.bufferedAmount<2e4)vite.send(JSON.stringify({n,l:etats}))};go();rappels=[12,35,90,250,800].map(d=>setTimeout(go,d))}
const envoie=m=>{if(fil?.readyState==='open')fil.send(JSON.stringify(m))};
window.WebSocket=class{constructor(){this.readyState=1;ui=this;setTimeout(pret)}
 send(t){const m=JSON.parse(t);if(m.type==='rejoindre')rejoint(m.nom,m.invitation||'');else if(m.type==='quitter'){envoie(m);coupe()}
  else if(m.type==='plein_ecran')pleinEcranWeb(m.on)
  else if(m.type==='input'&&(m.e.t==='g'||m.e.t==='gx')){if(fil?.readyState==='open')manette(m.e)}
  else if(m.type==='presse')navigator.clipboard?.readText().then(t=>dit({type:'accueil',canapes:[],presse:t.split('#').pop().trim().slice(0,40)})).catch(()=>dit({type:'accueil',canapes:[]}));
  else if(m.type==='input'||m.type==='want')envoie(m)}};
// iPhone : Safari ne laisse que la video passer en plein ecran, avec son propre lecteur
function pleinEcranWeb(on){const d=document.documentElement,f=d.requestFullscreen||d.webkitRequestFullscreen;
 if(f){const p=on?f.call(d,{navigationUI:'hide'}):(document.fullscreenElement||document.webkitFullscreenElement)&&(document.exitFullscreen||document.webkitExitFullscreen).call(document);p?.then?.(()=>on&&screen.orientation?.lock?.('landscape').catch(()=>{})).catch(()=>on&&pleinEcranVideo(1))}
 // le lecteur de l'iPhone cacherait la manette tactile
 else if(on&&montree())toast("Pour enlever les barres : Partager, puis « Sur l'écran d'accueil ».",6000);
 else pleinEcranVideo(on)}
function pleinEcranVideo(on){try{on?ecran.webkitEnterFullscreen():ecran.webkitDisplayingFullscreen&&ecran.webkitExitFullscreen()}catch{dit({type:'erreur',texte:"Ce navigateur refuse le plein écran : tourne ton téléphone."})}}
ecran.addEventListener('webkitbeginfullscreen',()=>dit({type:'plein_ecran',on:true}));
ecran.addEventListener('webkitendfullscreen',()=>{dit({type:'plein_ecran',on:false});if(ecran.srcObject)setTimeout(()=>ecran.play().catch(()=>{}),50)});
// le lecteur de l'iPhone a un bouton pause : du direct ne se met pas en pause
ecran.addEventListener('pause',()=>{if(pc&&ecran.srcObject)ecran.play().catch(()=>{})});
// au doigt, pas de survol : toucher l'image montre la barre
document.getElementById('v').addEventListener('pointerdown',e=>{if(e.pointerType==='touch')peek()});
document.addEventListener('webkitfullscreenchange',()=>dit({type:'plein_ecran',on:!!document.webkitFullscreenElement}));
document.addEventListener('fullscreenchange',()=>dit({type:'plein_ecran',on:!!document.fullscreenElement}));
// ---- la manette tactile : sur un telephone ou une tablette, tant qu'aucune vraie manette n'est la
const doigt=matchMedia('(pointer:coarse)').matches,tac=document.createElement('div'),bt=document.createElement('button');let choix=null,vraie=false;
const montree=()=>choix??(doigt&&!vraie);
{tac.id='tac';tac.setAttribute('aria-hidden','true');
 const el=(c,t='',b)=>{const e=document.createElement('i');e.className=c;e.textContent=t;if(b!==undefined)e.dataset.t=b;return e},groupe=(c,...l)=>{const e=el(c);e.append(...l);return e};
 const mg=el('man g'),md=el('man d'),croix=el('croix');mg.append(el('bille'));md.append(el('bille'));for(const d of['n','s','o','e'])croix.append(el('fl '+d));
 tac.append(groupe('haut g',el('b l','LT',6),el('b l','LB',4)),groupe('haut d',el('b l','RB',5),el('b l','RT',7)),mg,groupe('abxy',el('b a','A',0),el('b bb','B',1),el('b x','X',2),el('b y','Y',3)),croix,md,groupe('milieu',el('b m','⧉',8),el('b m','☰',9)));
 document.getElementById('bar').before(tac);bt.className='btn';bt.id='btac';document.getElementById('fs').before(bt);
 if(navigator.standalone||matchMedia('(display-mode:standalone)').matches)document.getElementById('fs').hidden=true;
 const doigts=new Map(),axes=[0,0,0,0],leve={},bits=()=>{let b=0;for(const d of doigts.values())b|=d.b;return b};
 const dessine=()=>{const b=bits();for(const e of tac.querySelectorAll('.b'))e.classList.toggle('on',!!(b>>e.dataset.t&1));['n','s','o','e'].forEach((c,i)=>croix.querySelector('.'+c).classList.toggle('on',!!(b>>12+i&1)))};
 // le pouce glisse d'un bouton a l'autre sans se lever ; la croix fait aussi les diagonales
 const suit=(d,x,y)=>{if(d.man){const k=d.man===mg?0:2,r=d.man.offsetWidth*.36;let dx=(x-d.x)/r,dy=(y-d.y)/r;const n=Math.hypot(dx,dy);if(n>1){dx/=n;dy/=n}axes[k]=dx;axes[k+1]=dy;d.man.firstChild.style.transform=`translate(${dx*r}px,${dy*r}px)`;return}
  if(d.croix){const q=croix.getBoundingClientRect(),dx=x-q.x-q.width/2,dy=y-q.y-q.height/2,n=Math.hypot(dx,dy);d.b=n<q.width*.1?0:(dy<-n*.38?1<<12:0)|(dy>n*.38?1<<13:0)|(dx<-n*.38?1<<14:0)|(dx>n*.38?1<<15:0);return}
  const t=document.elementFromPoint(x,y)?.closest?.('#tac .b');if(t)d.b=1<<t.dataset.t;else if(!d.garde)d.b=0};
 const lache=e=>{const d=doigts.get(e.pointerId);if(!d)return;doigts.delete(e.pointerId);if(d.man){const k=d.man===mg?0:2;axes[k]=axes[k+1]=0;d.man.firstChild.style.transform='';leve[k]=performance.now()}dessine()};
 tac.addEventListener('pointerdown',e=>{const c=e.target.closest('.man,.croix,.b');if(!c)return;e.preventDefault();try{tac.setPointerCapture(e.pointerId)}catch{}
  const d={b:0,x:e.clientX,y:e.clientY};if(c===mg||c===md){d.man=c;const k=c===mg?0:2;if([...doigts.values()].some(x=>x.man===c))return;
   // deux petits coups sur un joystick : on l'enfonce (L3, R3)
   if(performance.now()-(leve[k]||-1e4)<250)d.b=1<<(k?11:10)}else if(c===croix)d.croix=true;
  doigts.set(e.pointerId,d);suit(d,e.clientX,e.clientY);dessine()});
 tac.addEventListener('pointermove',e=>{const d=doigts.get(e.pointerId);if(d){suit(d,e.clientX,e.clientY);dessine()}});
 for(const t of['pointerup','pointercancel','lostpointercapture'])tac.addEventListener(t,lache);
 const tout=()=>{for(const i of[...doigts.keys()])lache({pointerId:i})};addEventListener('blur',tout);document.addEventListener('visibilitychange',tout);
 tac.addEventListener('touchstart',e=>{if(e.target!==tac)e.preventDefault()},{passive:false});tac.addEventListener('contextmenu',e=>e.preventDefault());
 const accorde=()=>{const m=montree();if(document.body.classList.contains('tac')!==m){document.body.classList.toggle('tac',m);if(!m)tout()}bt.textContent=m?'Cacher la manette':'Manette tactile'};
 bt.onclick=()=>{choix=!montree();accorde()};
 setInterval(()=>{const v=[...(navigator.getGamepads?.()||[])].some(g=>g?.connected&&g.mapping==='standard');if(v!==vraie){vraie=v;choix=null}accorde()},400);accorde();
 window.tactile=()=>{if(!montree())return null;const b=bits();return{buttons:Array.from({length:17},(_,i)=>({pressed:!!(b>>i&1),value:b>>i&1})),axes}}}
// ---- app.js est charge : on branche l'image et le son sur ses compteurs
function pret(){const $=i=>document.getElementById(i);exclus.add(2).add(3);window.sonPret=()=>{son.play().catch(()=>{})};
 const volume=()=>{garde.met('volume',$('vs').value);son.volume=$('vs').value/100};$('vs').oninput=volume;volume();
 document.querySelector('label[for=c]').textContent='Code';$('c').placeholder="Le code de l'hôte";if(code){$('c').value=code;document.body.classList.add('code-ok')}
 dit({type:'accueil',canapes:[]});attendu();placeFocus()}
function image(t,m){if(!ecran.srcObject)return;ecran.requestVideoFrameCallback(image);const c=document.getElementById('v');if(c.width!==m.width||c.height!==m.height){c.width=m.width;c.height=m.height}
 M.n++;recu=performance.now();if(saut){saut=false;toast('')}if(m.receiveTime)M.ret+=Math.max(0,m.expectedDisplayTime-m.receiveTime);
 if(veut&&!B.contains('live')){say('');B.add('live');c.focus();peek()}}
// l'hote se cale sur ce qui arrive vraiment ici, pas sur ce qu'il a envoye
let pese=null;
setInterval(async()=>{const p=pc;if(!p||p.connectionState!=='connected'){pese=null;return}let paire=null;const s=await p.getStats().catch(()=>[]);if(p!==pc)return;
 s.forEach(x=>{if(x.type==='candidate-pair'&&x.nominated&&x.state==='succeeded')paire=x;if(x.type==='inbound-rtp'&&x.kind==='video'){if(recues>=0)M.recues+=Math.max(0,x.framesReceived-recues);recues=x.framesReceived||0;const a=pese;pese=[x.bytesReceived||0,x.timestamp];if(a&&pese[1]>a[1]&&pese[0]>=a[0])envoie({type:'recu',mbps:(pese[0]-a[0])*8/1000/(pese[1]-a[1])})}});
 if(paire)dit({type:'lien',rtt:(paire.currentRoundTripTime||0)*1000,direct:true})},500);
addEventListener('pagehide',()=>envoie({type:'quitter'}));
}
