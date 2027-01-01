'use strict';
const $=i=>document.getElementById(i),calm=matchMedia('(prefers-reduced-motion:reduce)').matches,flat=matchMedia('(prefers-reduced-transparency:reduce),(prefers-contrast:more)').matches;
// petit PC : memes couleurs et memes formes, sans verre flou ni animations. Automatique (pas de carte graphique, ou affichage qui rame)
function leger(){if(document.body.classList.contains('leger'))return;document.body.classList.add('leger');for(const e of document.querySelectorAll('.glass'))e.style.backdropFilter='none'}
{const g=document.createElement('canvas').getContext('webgl'),d=g?.getExtension('WEBGL_debug_renderer_info');if(!g||/swiftshader|basic render|software|llvmpipe/i.test(d?g.getParameter(d.UNMASKED_RENDERER_WEBGL):''))leger();g?.getExtension('WEBGL_lose_context')?.loseContext()}
const spring=getComputedStyle(document.documentElement).getPropertyValue('--ressort').trim(),move=(el,k,o)=>calm||document.body.classList.contains('leger')?null:el.animate(k,{duration:800,easing:spring,...o});
// ---- vraie lentille : le bord du verre devie ce qu'il y a derriere (carte de deplacement calculee a la taille de l'element)
const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');svg.setAttribute('style','position:absolute;width:0;height:0');svg.setAttribute('aria-hidden','true');document.body.append(svg);const lenses={};
function lensFor(w,h,r,bez,pow,blur){const id=`l${w}x${h}x${r}x${bez}x${pow}`;if(!lenses[id]){lenses[id]=1;const c=document.createElement('canvas');c.width=w;c.height=h;const x=c.getContext('2d'),d=x.createImageData(w,h),a=d.data;
 for(let j=0,p=0;j<h;j++)for(let i=0;i<w;i++,p+=4){const X=i+.5-w/2,Y=j+.5-h/2,qx=Math.abs(X)-w/2+r,qy=Math.abs(Y)-h/2+r,mx=Math.max(qx,0),my=Math.max(qy,0),l=Math.hypot(mx,my),dist=-(l+Math.min(Math.max(qx,qy),0)-r);
  let nx=0,ny=0;if(l>0){nx=mx/l*Math.sign(X);ny=my/l*Math.sign(Y)}else if(qx>qy)nx=Math.sign(X);else ny=Math.sign(Y);
  const t=Math.max(0,1-dist/bez),m=t*t;a[p]=128-nx*m*127;a[p+1]=128-ny*m*127;a[p+2]=128;a[p+3]=255}
 x.putImageData(d,0,0);
 svg.insertAdjacentHTML('beforeend',`<filter id="${id}" filterUnits="userSpaceOnUse" x="0" y="0" width="${w}" height="${h}" color-interpolation-filters="sRGB"><feImage href="${c.toDataURL()}" x="0" y="0" width="${w}" height="${h}" preserveAspectRatio="none" result="m"/><feDisplacementMap in="SourceGraphic" in2="m" scale="${pow}" xChannelSelector="R" yChannelSelector="G"/></filter>`)}
 return `blur(${blur}px) url(#${id}) saturate(1.5)`}
function lens(el,{bez=22,pow=70,blur=5}={}){if(flat||document.body.classList.contains('leger'))return;const go=()=>{const w=el.offsetWidth,h=el.offsetHeight;if(w<20||h<20)return;const r=Math.min(parseFloat(getComputedStyle(el).borderTopLeftRadius)||0,w/2,h/2);el.style.setProperty('--lentille',lensFor(w,h,Math.round(r),Math.min(bez,Math.round(h/2)),pow,blur))};let t;new ResizeObserver(()=>{clearTimeout(t);t=setTimeout(go,60)}).observe(el);go()}
addEventListener('pointermove',e=>{const g=e.target.closest?.('.glass');if(g){const r=g.getBoundingClientRect();g.style.setProperty('--mx',e.clientX-r.left+'px');g.style.setProperty('--my',e.clientY-r.top+'px')}},{passive:true});
// ---- choix a bascule
function seg(el){const b=document.createElement('b');el.prepend(b);const go=()=>{const s=el.querySelector('input:checked+span');if(!s||!s.offsetWidth)return;const x=s.parentNode.offsetLeft;if(b.x!==undefined&&b.x!==x)move(b,[{scale:'1'},{scale:'1.22 .84',offset:.18},{scale:'1'}],{duration:620,easing:'ease-out'});b.x=x;b.style.width=s.offsetWidth+'px';b.style.transform=`translateX(${x}px)`};el.addEventListener('change',go);new ResizeObserver(go).observe(el);return go}
// ---- canape : place 2 = le pc du jeu, au milieu
const COL=['#ff9384','#8fd2ff','#f3f8f4','#c6b2ff','#86e0ae'],ini=n=>([...n.trim()][0]||'?').toUpperCase();
function couch(ou,plate){ou.innerHTML='<div class="arm"></div>'+COL.map(c=>`<div class="seat" style="--c:${c}"><div class="head"></div><div class="cush"></div><div class="plate glass">${plate}</div></div>`).join('')+'<div class="arm"></div>';return[...ou.querySelectorAll('.seat')]}
function bump(seat){const n=performance.now();if(n-(seat.t||0)<140)return;seat.t=n;move(seat.querySelector('.head'),[{transform:'none'},{transform:'scale(1.09,.88)',offset:.2},{transform:'none'}],{duration:480})}
// la tete saute de la carte d'accueil jusqu'a sa place
function saute(s,a){const h=s.querySelector('.head'),r=s.getBoundingClientRect(),dx=a.left+a.width/2-r.left-r.width/2,dy=a.top-(r.top-56);s.classList.add('in');if(calm||!r.width)return;
 h.animate([{transform:`translate(${dx}px,${dy}px)`,zIndex:3},{transform:`translate(${dx*.5}px,${Math.min(dy*.8,-40)}px) rotate(${Math.sign(-dx)*14}deg)`,offset:.45,easing:'cubic-bezier(.5,0,.9,.5)'},{transform:'scale(1.16,.8)',offset:.72,easing:'ease-out'},{transform:'scale(.96,1.05)',offset:.86},{transform:'none'}],{duration:950,easing:'ease-out'})}
const garde={lit:(k,d)=>{try{return localStorage[k]??d}catch{return d}},met:(k,v)=>{try{localStorage[k]=v}catch{}}};
const B=document.body.classList,choisi=(n,v)=>{const e=document.querySelector(`[name=${n}][value="${v}"]`);if(e)e.checked=true},coche=n=>+document.querySelector(`[name=${n}]:checked`).value;

// ================================================================ le fil avec l'appli
const ws=new WebSocket(new URL('ws',location.href).href.replace(/^http/,'ws'));ws.binaryType='arraybuffer';
const tx=m=>ws.readyState===1&&ws.send(JSON.stringify(m));
ws.onclose=()=>{raz();$('dead').style.display='grid'};
ws.onmessage=({data})=>{if(typeof data!=='string'){const g=data.byteLength>8&&new Uint8Array(data,0,1)[0];if(g===1)video(data);else if(g===2)son(data);else if(g===3)apercu(data);return}
 const m=JSON.parse(data);Object.hasOwn(RECU,m.type)&&RECU[m.type](m)};
const chezHote=()=>B.contains('hote'),assis=()=>B.contains('in-room');

// ================================================================ accueil
let essai=0,colle=false,fin=0,souci='';
const SI=couch(document.querySelector('#room .couch'),''),SH=couch(document.querySelector('#app .couch'),'<b>Place libre</b><span class="st"></span><span class="li"></span><span class="pad"><i class="dot"></i><span></span></span><div class="act"><label class="sw"><input type="checkbox"><span>Clavier<br>et souris</span></label><button class="btn">Virer</button></div><button class="btn ami" hidden>Enregistrer</button>');
SI[2].querySelector('.head').textContent='H';SI[2].querySelector('.plate').textContent='Hôte';
SI.forEach(s=>lens(s.querySelector('.plate'),{bez:16,pow:70,blur:2}));lens($('f'),{bez:30,pow:95});lens($('wait'),{bez:30,pow:95});lens($('pill'),{bez:20,pow:60,blur:4});
SH.forEach(s=>lens(s.querySelector('.plate'),{bez:24,pow:95,blur:2}));lens(document.querySelector('header'));lens($('dock'));
let tt;const say=(t,ms)=>{$('msg').textContent=t;$('wmsg').textContent=t;toast(t,ms)},toast=(t,ms)=>{if(t)$('toast').textContent=t;$('toast').classList.toggle('show',!!t);clearTimeout(tt);if(t&&ms)tt=setTimeout(()=>$('toast').classList.remove('show'),ms)};
const mine=()=>$('me').textContent=$('n').value.trim()?ini($('n').value):'?',hop=el=>move(el,[{transform:'none'},{transform:'scale(1.12,.86)',offset:.2},{transform:'none'}],{duration:550});
// quelqu'un t'attend sur le canape des qu'il y a une invitation
const attendu=()=>{if(!assis())SI[2].classList.toggle('in',!!$('c').value.trim())};
$('n').oninput=()=>{const a=$('me').textContent;if(mine()!==a)hop($('me'))};$('c').oninput=attendu;
const non=()=>move($('join'),[{translate:'0'},{translate:'-14px'},{translate:'11px'},{translate:'-6px'},{translate:'0'}],{duration:380,easing:'ease-out'});
const libre=()=>{essai=0;$('go').textContent='Rejoindre';$('creer').disabled=$('n').readOnly=$('c').readOnly=false};
const placeFocus=()=>($('n').value?($('c').value?$('go'):$('c')):$('n')).focus({preventScroll:true});
$('n').value=garde.lit('pseudo','');mine();placeFocus();move($('me'),[{transform:'translateY(80px)'},{transform:'none'}],{duration:1100,delay:150,fill:'backwards'});
// avant de rejoindre : proposer de fermer le reste. Rien a fermer, pas de reponse, ou un navigateur : on y va direct
const mn=$('menage'),[mOui,mNon]=mn.querySelectorAll('button');let prochain=null,finMenage=0;
const partir=m=>{sonPret();if(B.contains('web'))return rejoint(m);if(prochain)return;prochain=m;say('');tx({type:'ouvertes'});clearTimeout(finMenage);finMenage=setTimeout(suite,2500)};
const rejoint=m=>{essai=performance.now();$('go').textContent='Annuler';$('creer').disabled=$('n').readOnly=$('c').readOnly=true;say('Connexion…');tx(m)};
function suite(){clearTimeout(finMenage);const m=prochain;prochain=null;if(mn.matches(':popover-open'))mn.hidePopover();if(m&&!essai&&!assis()&&!chezHote())rejoint(m)}
const coches=()=>[...mn.querySelectorAll('input:checked')].map(e=>e.value),menageDit=()=>{const n=coches().length;mOui.disabled=!n;mOui.textContent=n===mn.querySelectorAll('input').length?'Tout fermer et rejoindre':n?`En fermer ${n} et rejoindre`:'Rien de coché'};
mn.addEventListener('change',menageDit);mn.addEventListener('toggle',e=>{if(e.newState==='closed'&&!mOui.dataset.va){prochain=null;clearTimeout(finMenage)}});
mNon.onclick=suite;mOui.onclick=()=>{mOui.dataset.va=1;mOui.disabled=mNon.disabled=true;mOui.textContent='Fermeture…';tx({type:'ferme',cles:coches()});finMenage=setTimeout(suite,8000)};
$('coller').onclick=()=>{colle=true;tx({type:'presse'})};
$('f').onsubmit=e=>{e.preventDefault();if(essai){if(performance.now()-essai>800){tx({type:'quitter'});libre();say('')}return}
 const nom=$('n').value.trim(),invitation=$('c').value.trim();if(!nom||!invitation){say(nom?"Colle l'invitation, ou crée ton canapé.":'Mets ton pseudo, que tes potes sachent qui tu es.');$(nom?'c':'n').focus();non();return}
 garde.met('pseudo',nom);partir({type:'rejoindre',invitation,nom})};
$('creer').onclick=()=>{garde.met('pseudo',$('n').value.trim());$('creer').disabled=true;say('');tx({type:'creer',nom:$('n').value.trim()});setTimeout(()=>{if(!essai)$('creer').disabled=false},4000)};
// les canapes ou on est enregistre : un clic, pas de code
function mesCanapes(l){const d=$('mes');d.replaceChildren(...l.map(c=>{const e=document.createElement('div'),b=document.createElement('button'),x=document.createElement('button');b.type=x.type='button';b.className=x.className='btn';b.textContent=b.title='Chez '+c.nom;x.textContent='×';x.title='Oublier ce canapé';x.setAttribute('aria-label','Oublier le canapé de '+c.nom);
 x.onclick=()=>tx({type:'oublie_canape',qui:c.qui});b.onclick=()=>{if(essai)return;const nom=$('n').value.trim();if(!nom){say('Mets ton pseudo, que tes potes sachent qui tu es.');$('n').focus();return non()}
  garde.met('pseudo',nom);partir({type:'rejoindre',canape:c.qui,nom})};e.append(b,x);return e}));d.hidden=!l.length;$('join').classList.toggle('connu',!!l.length)}
// la mise a jour vient de l'hote, et sa signature est verifiee par l'appli
const majDit=(t,oui,non)=>{const[s,a,b]=$('maj').children;s.textContent=t;a.hidden=!oui;b.hidden=!non;$('maj').hidden=!t};
$('maj').children[1].onclick=()=>{majDit('Téléchargement…');tx({type:'maj'})};$('maj').children[2].onclick=()=>{majDit('');plusTard=majV};
let majV='',plusTard='';$('bilan').querySelector('button').onclick=()=>tx({type:'copie_bilan'});
// les vibrations du jeu, sur la vraie manette ; a relancer, Chrome les coupe au bout de 5 s
let vib=null;const vibre=()=>{const a=[...navigator.getGamepads()].find(g=>g&&g.connected&&g.mapping==='standard')?.vibrationActuator;if(!a||!vib)return;if(vib[0]||vib[1])a.playEffect('dual-rumble',{duration:1500,strongMagnitude:vib[0]/255,weakMagnitude:vib[1]/255}).catch(()=>{});else{a.reset().catch(()=>{});vib=null}};setInterval(()=>vib&&vibre(),1000);
// retour a l'accueil : tout est coupe et range
function raz(){if(vib){vib=[0,0];vibre()}majDit('');finVideo();finSon();lienWeb({});for(const p of['amis','regl'])if($(p).matches(':popover-open'))$(p).hidePopover();relache();if(document.pointerLockElement)document.exitPointerLock();clavier(false);dernier='';you=-1;roster=[];tele(false);sonne(false);V.forEach(leave);prevenu=0}
function maison(t=''){if(plein)tx({type:'plein_ecran',on:false});B.remove('live','in-room','hote','pad-ok','ok','hit');raz();had=false;pt('Branche ta manette et appuie sur un bouton');SI.forEach(s=>s.classList.remove('in'));$('msg').textContent=$('wmsg').textContent=t;toast('');libre();attendu();placeFocus()}
const quitte=()=>{relache();tx({type:'quitter'});maison('Tu as quitté le canapé.')};

const RECU={
 apps(m){if(document.activeElement!==$('src'))sources(m.apps||[])},
 vibre(m){if(assis()){vib=[m.g|0,m.p|0];vibre()}},
 maj(m){if(m.etat==='dispo'){majV=m.version;if(chezHote()||m.version===plusTard)return;majDit(`Canapé ${m.version} est sorti.`,1,1)}else if(m.etat==='cours')majDit(`Téléchargement… ${m.pc} %`);else if(m.etat==='pret')majDit('Canapé se relance…');else majDit(m.texte,1,1)},
 ouvertes(m){clearTimeout(finMenage);if(!prochain)return;const l=m.apps||[];if(!l.length)return suite();delete mOui.dataset.va;mNon.disabled=false;
  mn.querySelector('ul').replaceChildren(...l.map(a=>{const e=document.createElement('li'),k=document.createElement('label'),c=document.createElement('input'),n=document.createElement('span'),t=document.createElement('small');c.type='checkbox';c.checked=true;c.value=a.cle;n.textContent=n.title=a.nom;t.textContent=/discord/i.test(a.nom)?'coupe le vocal':a.mo>=1000?(a.mo/1024).toFixed(1).replace('.',',')+' Go':a.mo+' Mo';k.append(c,n,t);e.append(k);return e}));
  menageDit();mn.showPopover();mOui.focus()},
 fermees(m){const r=m.reste||[];if(r.length)setTimeout(()=>toast('Resté ouvert, ce PC le protège : '+r.slice(0,3).join(', ')+(r.length>3?` et ${r.length-3} de plus`:'')+'.',8000),1500);suite()},
 bilan(m){$('bilan').querySelector('button').textContent='Copier';$('bilan').querySelector('ul').replaceChildren(...(m.potes||[]).map(p=>{const e=document.createElement('li'),n=document.createElement('b'),i=document.createElement('small'),a=document.createElement('p');n.textContent=p.nom;i.textContent=p.image;a.textContent=p.avis;e.classList.toggle('bien',!!p.bien);e.append(n,i,a);return e}));$('bilan').showPopover()},
 bilan_copie(){$('bilan').querySelector('button').textContent='Copié'},
 ami(m){if(chezHote()){const v=V.get(m.id);if(v)amiDit(v,m.on)}else if(m.neuf)toast(m.on?`${m.nom} t'a enregistré : la prochaine fois, pas besoin de code.`:"Tu n'es plus enregistré ici.",6000)},
 amis(m){amis(m.amis||[])},
 // (l'appli le renvoie aussi quand une session se termine d'elle-meme)
 accueil(m){$('ver').textContent=m.version?'v'+m.version:'';if(chezHote()||assis())maison(souci);souci='';
  if(m.pseudo&&!$('n').value){$('n').value=m.pseudo;mine();placeFocus()}mesCanapes(m.canapes||[]);if(m.derniere&&!$('c').value&&!m.canapes?.length){$('c').value=m.derniere;attendu();$('msg').textContent='Canapé est à jour. Tu peux rejoindre ton pote.'}
  const p=info.invitation?.includes(m.presse)?null:m.presse;if(p&&!essai&&(colle||!$('c').value)){$('c').value=p;attendu();$('msg').textContent=colle?'':$('msg').textContent||'Invitation trouvée dans ton presse-papiers.';placeFocus()}
  else if(colle){$('msg').textContent="Rien à coller : copie d'abord l'invitation de ton pote.";$('c').focus()}colle=false},
 refus(m){libre();if(assis())maison(m.texte);else{say(m.texte);non();$('c').select()}},
 coupe(m){maison(m.texte)},
 erreur(m){souci=m.texte;if(chezHote())return toast(m.texte,7000);if(!assis())libre();say(m.texte,7000)},
 // ---- invite
 entre(m){me=m.nom;$('hi').textContent='Tu es installé, '+me;arrive();demande();if(had)pt('Manette - '+me)},
 roster(m){arrive();roster=m.list;const first=you<0;you=m.you;SI.forEach((s,i)=>{if(i===2)return;const p=roster.find(x=>x.place===i);if(!p){s.classList.remove('in');return}
   s.querySelector('.head').textContent=ini(p.nom);s.querySelector('.plate').textContent=p.id===you?'Toi':p.nom;s.querySelector('.plate').title=p.nom;
   if(p.id===you&&first)saute(s,depart);else s.classList.add('in')});
  $('who').replaceChildren(...[{place:2,nom:'Hôte'},...roster].map(p=>{const e=document.createElement('i');e.textContent=ini(p.nom);e.title=p.nom;e.style.background=COL[p.place];return e}))},
 status(m){arrive();veut=false;B.remove('live');say(m.texte)},
 image(m){arrive();veut=!!m.on;if(!m.on)B.remove('live')},
 kbm(m){clavier(m.on,m.on);if(m.on)peek()},
 lien(m){lien=m},
 plein_ecran(m){plein=!!m.on;$('fs').textContent=plein?'Quitter le plein écran':'Plein écran';verrou()},
 // ---- hote
 hote(m){hote(m)},viewer(m){sit(m)},'viewer-left'(m){const v=V.get(m.id);v&&leave(v)},
 'viewer-info'(m){const v=V.get(m.id);v&&etat(v,m)},manette(m){const v=V.get(m.id);v&&padHit(v)},
 ecran(m){tele(m.on);$('sv').textContent=m.erreur||'';$('screen').disabled=false},
 son(m){sonne(m.on,m)},
 web(m){lienWeb(m)},
 copie(){$('copy').textContent='Invitation copiée';move($('copy'),[{scale:'1'},{scale:'1.08 .9',offset:.2},{scale:'1'}],{duration:500});clearTimeout(fin);fin=setTimeout(()=>$('copy').textContent="Copier l'invitation",2000)}
};

// ================================================================ chez l'hote
const V=new Map(),q=(v,s)=>v.el.querySelector(s);let info={},allumee=false,prevenu=0;
{const s=SH[2];s.classList.add('moi');s.querySelector('b').textContent='Toi';s.querySelector('.head').textContent='T';s.querySelector('.st').textContent='Ce pc';for(const c of['.act','.pad','.li','.ami'])s.querySelector(c).remove();
 const b=document.createElement('button');b.className='btn';b.textContent='Quitter';s.querySelector('.plate').append(b);
 b.onclick=()=>{if(V.size&&performance.now()-prevenu>3000){prevenu=performance.now();b.textContent='Sûr ?';b.title='Tes potes seront déconnectés';setTimeout(()=>{b.textContent='Quitter';b.title=''},3000);return}b.textContent='Quitter';tx({type:'quitter'});maison()}}
const segEcran=seg($('secr'));seg($('sfps'));seg($('sres'));choisi('fps',garde.lit('fps','60'));choisi('res',garde.lit('max','1440'));
function hote(m){info=m;$('code').textContent=m.code;const n=$('net');n.textContent=m.manettes===true?'':'Manettes indisponibles : '+m.manettes;ecrans(m.ecrans||[]);sources(m.apps||[]);amis(m.amis||[]);regles(m.regles||{});
 if(chezHote())return;const a=$('me').getBoundingClientRect();libre();toast('');tx({type:'fps',v:coche('fps')});tx({type:'max',res:coche('res')});
 majDit('');B.add('hote');B.remove('pad-ok','ok','hit');saute(SH[2],a);document.querySelector('#app .couch').animate?.(calm?[]:[{transform:'translateY(72px)'},{transform:'none'}],{duration:700,easing:'cubic-bezier(.3,0,.2,1)'});$('screen').focus({preventScroll:true})}
function ecrans(l){const s=$('secr'),avant=s.querySelector('input:checked')?.value??garde.lit('ecran','');s.querySelectorAll('label').forEach(e=>e.remove());s.hidden=l.length<2;
 l.forEach((e,i)=>{const b=document.createElement('label'),r=document.createElement('input'),t=document.createElement('span');r.type='radio';r.name='ecran';r.value=e.id;r.checked=e.principal;t.textContent=`Écran ${i+1}`;b.title=`${e.nom}, ${e.w} x ${e.h}${e.principal?' (principal)':''}`;b.append(r,t);s.append(b)});
 for(const r of s.querySelectorAll('input'))if(r.value===avant)r.checked=true;segEcran()}
$('secr').addEventListener('change',e=>garde.met('ecran',e.target.value));
function sources(l){const s=$('src'),avant=s.value;while(s.options.length>1)s.lastChild.remove();for(const a of l){const o=document.createElement('option');o.value=a.pid;o.textContent=a.nom;s.append(o)}s.value=avant;if(s.selectedIndex<0){s.value='tout';if(sonOn)sonDit()}}
function sit(m){const vu=V.get(m.id);if(vu)leave(vu);const el=SH[m.place];if(!el||m.place===2)return;for(const v of V.values())if(v.el===el)leave(v);
 const v={id:m.id,nom:m.nom,el};V.set(m.id,v);el.classList.add('in');q(v,'b').textContent=q(v,'b').title=m.nom;q(v,'.head').textContent=ini(m.nom);q(v,'.st').textContent=allumee?'Connexion…':"Attend l'image";q(v,'.li').textContent='';padState(v,false);move(q(v,'.plate'),[{scale:'.86'},{scale:'1'}]);
 const k=q(v,'input');k.checked=false;k.onchange=()=>tx({type:'kbm',id:v.id,on:k.checked});q(v,'button').onclick=()=>tx({type:'virer',id:v.id});const a=q(v,'.ami');a.hidden=!m.enregistrable;amiDit(v,m.ami);a.onclick=()=>tx({type:'ami',id:v.id,on:!v.ami})}
const amiDit=(v,on)=>{const b=q(v,'.ami');v.ami=!!on;b.classList.toggle('oui',v.ami);b.textContent=v.ami?'Enregistré':'Enregistrer';b.title=v.ami?'Il entre sans code. Clique pour l’oublier.':'La prochaine fois, il entrera sans code'};
function amis(l){$('bamis').hidden=!l.length;if(!l.length&&$('amis').matches(':popover-open'))$('amis').hidePopover();$('amis').querySelector('ul').replaceChildren(...l.map(a=>{const e=document.createElement('li'),n=document.createElement('span'),b=document.createElement('button');n.textContent=n.title=a.nom;b.className='btn';b.textContent='Oublier';b.onclick=()=>tx({type:'oublie',qui:a.qui});e.append(n,b);return e}))}
function leave(v){clearTimeout(v.hit);v.el.classList.remove('in');q(v,'b').textContent='Place libre';q(v,'b').title='';V.delete(v.id)}
function padState(v,on){const p=q(v,'.pad');v.pad=on;p.classList.toggle('ok',on);p.lastChild.title=p.lastChild.textContent=on?'Manette - '+v.nom:info.manettes===true?'Pas de manette':'Manettes indisponibles'}
function padHit(v){if(!v.pad)padState(v,true);const p=q(v,'.pad');p.classList.add('hit');bump(v.el);clearTimeout(v.hit);v.hit=setTimeout(()=>p.classList.remove('hit'),120)}
const NOMS=['','H264','HEVC','AV1'];
function etat(v,m){const s=q(v,'.st'),l=q(v,'.li'),ms=Math.round(m.rtt||0);if(!!m.manette!==v.pad)padState(v,!!m.manette);
 s.textContent=allumee?m.h?`${m.h}p à ${Math.round(m.fps||0)} fps`:'Connexion…':"Attend l'image";s.title=m.h?`${NOMS[m.codec]||''}, ${(m.mbps||0).toFixed(1).replace('.',',')} Mb/s`:'';
 l.classList.toggle('pb',!!m.sature);l.textContent=`${ms} ms, `+(m.sature?m.direct?'connexion limite':'relais limite':m.direct?'direct':'relais');
 l.title=(m.direct?'Connexion directe':'Pas de connexion directe possible : ça passe par un relais')+`, ping ${ms} ms`+(m.sature?'. Sa connexion ne suit pas, la qualité baisse toute seule.':'')}
$('copy').onclick=()=>tx({type:'copier'});
// le lien pour ceux qui n'ont pas l'appli
let finWeb=0;$('web').onclick=()=>tx({type:'web',on:true});$('webfin').onclick=()=>{$('regl').hidePopover();tx({type:'web',on:false})};
function lienWeb(m){const b=$('web'),ok=m.etat==='pret';b.disabled=m.etat==='cours';$('webfin').hidden=!ok;clearTimeout(finWeb);b.textContent=m.etat==='cours'?'Création, 20 s…':ok?m.copie?'Lien web copié':'Copier le lien web':'Lien web';
 if(ok){finWeb=setTimeout(()=>b.textContent='Copier le lien web',2000);if(!m.copie)toast(m.lien,15000)}else if(m.texte)toast(m.texte,12000)}
// les reglages : chaque changement part tout de suite
const REG=[...document.querySelectorAll('#regl select')];
const regles=r=>{for(const s of REG)if(r[s.name]!==undefined)s.value=String(r[s.name])};
for(const s of REG)s.onchange=()=>tx({type:'regles',v:Object.fromEntries(REG.map(x=>[x.name,JSON.parse(x.value)]))});
// ---- la tele : un petit apercu, et sa lumiere dans le salon (une mini image de 32x18, donc ca coute rien)
const pv=$('pv').getContext('2d',{alpha:false}),amb=$('amb').getContext('2d',{alpha:false});let lum=0;
function apercu(b){const d=new DataView(b),w=d.getUint16(4,true),h=d.getUint16(6,true),c=$('pv');if(!w||!h||b.byteLength<8+w*h*4)return;if(c.width!==w||c.height!==h){c.width=w;c.height=h}
 pv.putImageData(new ImageData(new Uint8ClampedArray(b,8,w*h*4),w,h),0,0);const n=performance.now();if(allumee&&n-lum>240&&!document.hidden){lum=n;amb.drawImage(c,0,0,32,18)}}
function tele(on){if(on&&!allumee){pv.fillRect(0,0,9e3,9e3)}allumee=!!on;B.toggle('on',allumee);$('cut').hidden=!allumee;for(const v of V.values()){q(v,'.st').textContent=allumee?'Connexion…':"Attend l'image"}}
$('screen').onclick=()=>{$('sv').textContent='';$('screen').disabled=true;setTimeout(()=>$('screen').disabled=false,6000);const e=document.querySelector('[name=ecran]:checked');tx(e?{type:'ecran',on:true,id:e.value}:{type:'ecran',on:true})};
$('cut').onclick=()=>tx({type:'ecran',on:false});
$('sfps').addEventListener('change',()=>{garde.met('fps',coche('fps'));tx({type:'fps',v:coche('fps')})});$('sres').addEventListener('change',()=>{garde.met('max',coche('res'));tx({type:'max',res:coche('res')})});
// ---- le son du jeu
let sonOn=false,muet=0,exclu='';const source=()=>$('src').value==='tout'?'tout':+$('src').value;
const sonDit=(t,pb)=>{$('sa').lastChild.textContent=t??(sonOn?source()==='tout'?`Tes potes entendent tout${exclu?' sauf '+exclu:' le PC'}.`:'Tes potes entendent '+$('src').selectedOptions[0].textContent+'.':source()==='tout'?'Discord ne sera pas entendu.':'Le reste du PC ne sera pas entendu.');$('sa').classList.toggle('pb',!!pb)};
function sonne(on,m={}){const change=on!==sonOn;sonOn=!!on;if('exclu' in m)exclu=m.exclu||'';$('audio').textContent=sonOn?'Couper le son':'Ajouter le son du jeu';$('sa').classList.toggle('ok',sonOn);const t=performance.now();if(change)muet=t;
 if(m.niveau>.002)muet=t;$('sa').style.setProperty('--niv',Math.min(1,Math.sqrt(m.niveau||0)*1.3).toFixed(2));sonDit(m.erreur||(sonOn&&t-muet>4000?"Rien ne joue pour l'instant.":change&&!sonOn&&m.type?'Son coupé.':undefined),!!m.erreur)}
$('audio').onclick=()=>tx(sonOn?{type:'son',on:false}:{type:'son',on:true,source:source()});
$('src').onchange=()=>{exclu='';sonDit();if(sonOn)tx({type:'son',on:true,source:source()})};

// ================================================================ chez un invite
let you=-1,roster=[],me='',depart=null,lien=null,plein=false,pk;
function arrive(){if(assis())return;depart=$('me').getBoundingClientRect();B.add('in-room');libre();SI[2].classList.add('in');say('')}
function peek(){$('bar').classList.add('show');clearTimeout(pk);pk=setTimeout(()=>$('bar').classList.remove('show'),4000)}
$('x').onclick=$('part').onclick=quitte;
// ---- qualite : a chacun la sienne, avec les codecs que la carte graphique d'ici sait decoder, le meilleur d'abord (H264 toujours en secours)
const NIV={1:n=>'avc1.6400'+(n>2088960?'33':n>921600?'2a':'20'),2:n=>'hev1.1.6.L'+(n>2088960?153:n>921600?123:120)+'.B0',3:n=>'av01.0.'+(n>2088960?13:n>921600?'09':'08')+'M.08'};
const reglage=(c,w,h)=>({codec:NIV[c](w*h),codedWidth:w,codedHeight:h,optimizeForLatency:true,hardwareAcceleration:mode[c],colorSpace:{primaries:'bt709',transfer:'bt709',matrix:'bt709',fullRange:false}});
const mode={1:'prefer-hardware',2:'prefer-hardware',3:'prefer-hardware'},exclus=new Set();$('qs').value=garde.lit('image','auto');if(!$('qs').value)$('qs').value='auto';
async function sait(c,h){const w=h*16/9,r=reglage(c,w,h);r.hardwareAcceleration='prefer-hardware';try{if(!(await VideoDecoder.isConfigSupported(r)).supported)return false;
 const m=await navigator.mediaCapabilities?.decodingInfo({type:'file',video:{contentType:`video/mp4; codecs="${r.codec}"`,width:w,height:h,bitrate:2e7,framerate:60}}).catch(()=>null);return!m||m.supported&&m.powerEfficient}catch{return false}}
// Auto : on part de ce que l'ecran affiche vraiment, on descend si ce PC ne suit pas, on remonte prudemment
const CRANS=[[540,30],[720,30],[720,60],[1080,60],[1440,60]],A={cran:-1,haut:4,mal:0,change:0,patience:30000,mou:false};
let debut0=0;const auto=()=>$('qs').value==='auto',plafond=()=>{const h=Math.min(innerHeight,innerWidth*9/16)*devicePixelRatio;let i=CRANS.findIndex(c=>c[1]===60&&c[0]>=h*.92);if(i<0)i=4;return Math.min(i,A.mou?2:4)};
async function depart0(){A.mou=!await sait(1,720);A.haut=plafond();A.cran=A.haut;A.mal=0;A.change=debut0=performance.now();A.patience=30000}
function suit(recues,n,ret){if(!auto()||A.cran<0||document.hidden)return;const t=performance.now(),d=t-A.change;A.haut=plafond();if(A.cran>A.haut){A.cran=A.haut;A.change=t;A.mal=0;return demande()}
 if(d<5000||t-debut0<8000||recues<10)return;const rate=n<recues*.8||ret>110;A.mal=rate?A.mal+1:Math.max(0,A.mal-.5);
 if(A.mal>=3){A.mal=0;if(A.cran>0){if(d<12000)A.patience=Math.min(A.patience*2,300000);A.cran--;A.change=t;demande()}else A.change=t;if(A.cran<2)leger()}
 else if(A.cran<A.haut&&!A.mal&&d>A.patience){A.cran++;A.change=t;demande()}}
let tour=0;async function demande(){const t=++tour,l=[];if(auto()&&A.cran<0){await depart0();if(t!==tour)return}const[res,fps]=auto()?CRANS[A.cran]:[+$('qs').value,60];for(const c of[3,2,1])if(!exclus.has(c)&&await sait(c,res))l.push(c);if(t!==tour||!assis())return;
 if(!l.includes(1)){if(!await sait(1,res))mode[1]='no-preference';l.push(1)}if(t===tour)tx({type:'want',res,fps,codecs:l})}
$('qs').onchange=()=>{garde.met('image',$('qs').value);A.cran=-1;demande();$('v').focus()};

// ---- image : toujours la plus recente au prochain rafraichissement, jamais de file.
// (canvas 2D : memes couleurs et meme vitesse que WebGL et WebGPU, une copie de moins, et il se repare tout seul si la carte plante)
const cx=$('v').getContext('2d',{alpha:false});let dec=null,conf='',flux=-1,vieux=-1,seq=0,cle=true,veut=false,pret=null,prevu=0,demandee=0,recu=0,sorti=0,ouvert=0,trop=0,saut=false;
const vol=new Map(),M={recues:0,n:0,dec:0,ndec:0,ret:0,pannes:0,reprises:0,perdues:0,remplacees:0,avalees:0},fautes=[];window.stat={M};
const imageCle=()=>{const t=performance.now();if(t-demandee>250){demandee=t;tx({type:'image_cle'})}};
function video(b){if(b.byteLength<25||!assis())return;const d=new DataView(b),k=d.getUint8(1)&1,c=d.getUint8(2),w=d.getUint16(4,true),h=d.getUint16(6,true),s=d.getUint32(8,true),f=d.getUint32(12,true),ts=Number(d.getBigUint64(16,true)),t=performance.now();
 if(!NIV[c]||!w||!h||f===vieux)return;recu=t;M.recues++;if(saut){saut=false;toast('')}
 if(f!==flux){vieux=flux;flux=f;cle=true;veut=true}
 else{const e=s-seq|0;if(e<=0)return;if(e>1){M.perdues+=e-1;cle=true}}
 seq=s;if(cle&&!k)return imageCle();
 // l'appareil ne suit plus (ou le decodeur boude) : on jette tout et on repart sur une image cle
 if(dec&&sorti>ouvert&&vol.size>6){if(!trop)trop=t;else if(t-trop>250){trop=0;M.reprises++;faute(c);ferme();cle=true;if(!k)return imageCle()}}else trop=0;
 const n=c+'/'+w+'x'+h+'/'+mode[c];if(k&&(n!==conf||!dec||dec.state!=='configured'))ouvre(n,c,w,h);if(!dec)return imageCle();cle=false;
 vol.set(ts,t);try{dec.decode(new EncodedVideoChunk({type:k?'key':'delta',timestamp:ts,data:new Uint8Array(b,24)}))}catch(e){panne(c,e)}}
function ouvre(n,c,w,h){ferme();conf=n;ouvert=performance.now();const moi=dec=new VideoDecoder({output:f=>{if(moi!==dec)return f.close();const t=sorti=performance.now(),a=vol.get(f.timestamp);let nb=0;for(const x of vol.keys())if(x<=f.timestamp){vol.delete(x);nb++}else break;
   if(nb>1){M.avalees+=nb-1;imageCle()}  // une image avalee sans rien dire : la suite est surement abimee
   if(a!==undefined){M.dec+=t-a;M.ndec++;f.arrivee=a}if(pret){pret.close();M.remplacees++}pret=f;prevu||=requestAnimationFrame(dessine)},error:e=>moi===dec&&panne(c,e)});
 try{dec.configure(reglage(c,w,h))}catch(e){panne(c,e)}}
function ferme(){vol.clear();const d=dec;dec=null;conf='';if(d&&d.state!=='closed')d.close()}
// jamais d'ecran fige : decodeur neuf + image cle. S'il insiste, on lache la carte graphique, puis ce codec
function panne(c,e){console.warn('décodeur',e?.message||e);M.pannes++;ferme();cle=true;faute(c);imageCle()}
function faute(c){const t=performance.now();fautes.push(t);while(t-fautes[0]>8000)fautes.shift();if(fautes.length<4)return;fautes.length=0;if(c>1){exclus.add(c);demande()}else if(mode[1]==='prefer-hardware')mode[1]='no-preference';else toast('Ton PC a du mal à suivre : essaie une image plus petite.',7000)}
function dessine(){prevu=0;const f=pret,c=$('v');pret=null;if(!f)return;if(c.width!==f.displayWidth||c.height!==f.displayHeight){c.width=f.displayWidth;c.height=f.displayHeight}
 cx.drawImage(f,0,0,c.width,c.height);M.n++;if(f.arrivee)M.ret+=performance.now()-f.arrivee;f.close();if(veut&&!B.contains('live')){say('');B.add('live');$('v').focus();peek()}}
function finVideo(){ferme();if(pret)pret.close();pret=null;flux=vieux=-1;cle=true;veut=false;recu=0;saut=false;lien=null;fautes.length=0}
setInterval(()=>{const t=performance.now();if(!assis())return;if(dec&&vol.size&&recu>t-1000&&t-Math.max(sorti,ouvert)>1500)panne(+conf[0],'plus rien ne sort');
 if(B.contains('live')&&t-recu>1500&&!saut){saut=true;toast('La connexion saute, ça essaie de revenir…')}},250);
setInterval(()=>{if(!assis())return;const n=M.n,r=x=>Math.round(x*10)/10,s={type:'stats',fps:n,decode_ms:r(M.ndec?M.dec/M.ndec:0),retard_ms:r(n?M.ret/n:0)};Object.assign(window.stat,s,{decodees:M.ndec,h:$('v').height,codec:NOMS[conf[0]]});const recues=M.recues;M.recues=M.n=M.dec=M.ndec=M.ret=0;if(!veut)return;tx(s);suit(recues,n,s.retard_ms);
 $('s').textContent=`${$('v').height}p, ${n} fps`+(lien?`, ping ${Math.round(lien.rtt)} ms${lien.direct?'':' (relais)'}`:'')},1000);

// ---- son : Opus -> petit tampon (20 a 40 ms, plus si la connexion tremble) qui se recale tout seul, sans clic
const TAMPON=`registerProcessor('tampon',class extends AudioWorkletProcessor{
constructor(){super();this.N=48000;this.v=[new Float32Array(48000),new Float32Array(48000)];this.vide();this.cible=1440;this.trous=this.bouche=this.sauts=0;this.port.onmessage=e=>this.ecrit(e.data)}
vide(){this.e=this.l=0;this.joue=false;this.moy=this.tours=0;this.min=this.calme=1e9;this.t=0;this.arret=-1e9;this.suite=null;this.h=0;this.neuf=true}
// n echantillons perdus : on prolonge le son en miroir, de plus en plus bas, et on fond dans la suite
trou(n){const N=this.N,b=this.e;for(let c=0;c<2;c++){const v=this.v[c],q=new Float32Array(96);for(let i=0;i<n+96;i++){const s=i<1440&&i<b?v[(b-1-i)%N]*(1-i/1440):0;if(i<n)v[(b+i)%N]=s;else q[i-n]=s}(this.suite||=[])[c]=q}this.e+=n;this.bouche++}
ecrit(m){this.neuf=true;if(m.trou)return this.trou(m.trou);const N=this.N,n=m.g.length,s=this.suite;for(let c=0;c<2;c++){const v=this.v[c],x=c?m.d:m.g;for(let i=0;i<n;i++)v[(this.e+i)%N]=s&&i<96?s[c][i]*(1-i/96)+x[i]*i/96:x[i]}this.suite=null;this.e+=n;if(this.e-this.l>40000)this.l=this.e-this.cible}
process(_,[o]){const N=this.N,n=o[0].length,g=o[0],d=o[1]||o[0];this.h+=n;let niv=this.e-this.l;
 // plus rien a jouer : le temps passe quand meme, pour reprendre pile ou on en serait. Une longue pause repart de zero
 if(!this.joue){const court=this.h-this.arret<24000;if(!this.neuf&&court)this.l+=n;else if(niv<0){this.l=this.e;niv=0}if(!this.neuf||niv<this.cible*(court?.7:1)){this.dit();return true}
  if(court){this.trous++;this.calme=this.tours=0;this.cible=Math.min(3840,this.cible+240)}else{this.l=this.e-this.cible;niv=this.cible}this.moy=niv;this.min=1e9;this.t=0;this.monte=true;this.joue=true}
 this.moy+=(niv-this.moy)*.01;this.min=Math.min(this.min,niv);const ec=this.moy-this.cible,pas=Math.abs(ec)<96?1:1+Math.max(-.005,Math.min(.005,ec/96000));
 let saut=0;if(niv>this.cible+3360){saut=niv-this.cible;this.moy=this.cible;this.sauts++}  // trop de retard d'un coup : on saute, en fondu
 const fin=niv-saut<n*pas*2+4,v0=this.v[0],v1=this.v[1],lit=(v,p)=>{const i=Math.floor(p),f=p-i,a=v[(i+N-1)%N],b=v[i%N],c=v[(i+1)%N],e=v[(i+2)%N];return b+.5*f*(c-a+f*(2*a-5*b+4*c-e+f*(3*(b-c)+e-a)))};
 for(let i=0;i<n;i++){const p=this.l+i*pas,k=i/n;let x=lit(v0,p),y=lit(v1,p);if(saut){x=x*(1-k)+lit(v0,p+saut)*k;y=y*(1-k)+lit(v1,p+saut)*k}const w=(this.monte?k:1)*(fin?1-k:1);g[i]=x*w;d[i]=y*w}
 this.l+=n*pas+saut;this.monte=false;if(fin){this.joue=this.neuf=false;this.arret=this.h}
 // ca monte vite quand on frole le vide, ca ne redescend qu'apres 10 s tranquilles, en gardant 10 ms de marge
 if((this.t+=n)>=96000){if(this.min<336)this.cible=Math.min(3840,this.cible+96);this.calme=Math.min(this.calme,this.min);this.min=1e9;this.t=0;if(++this.tours>4){if(this.calme>624)this.cible=Math.max(960,this.cible-Math.min(480,Math.round(this.calme)-480));this.calme=1e9;this.tours=0}}this.dit();return true}
dit(){if((this.h&65535)<128)this.port.postMessage({niveau:Math.round(this.moy/4.8)/10,cible:this.cible/48,trous:this.trous,bouche:this.bouche,sauts:this.sauts})}})`;
let ac=null,tampon=null,gain=null,oreille=null,suiv=-1;
const volume=()=>{const v=$('vs').value/100;garde.met('volume',$('vs').value);if(gain)gain.gain.setTargetAtTime(v,ac.currentTime,.015)};$('vs').value=garde.lit('volume','100');$('vs').oninput=volume;$('vs').onchange=()=>$('v').focus();
async function sonPret(){if(ac){if(ac.state!=='running')ac.resume().catch(()=>{});return}const a=ac=new AudioContext({sampleRate:48000,latencyHint:'interactive'});window.stat.ac=a;a.resume().catch(()=>{});a.onerror=()=>{if(a===ac){finSon();sonPret()}};
 const u=URL.createObjectURL(new Blob([TAMPON],{type:'text/javascript'}));try{await a.audioWorklet.addModule(u);if(a!==ac)return;gain=new GainNode(a,{gain:$('vs').value/100});gain.connect(a.destination);tampon=new AudioWorkletNode(a,'tampon',{numberOfInputs:0,outputChannelCount:[2]});tampon.connect(gain);tampon.port.onmessage=e=>window.stat.son=e.data;window.stat.gain=gain}catch(e){console.warn('son',e)}finally{URL.revokeObjectURL(u)}}
function son(b){if(b.byteLength<17||!assis())return;if(!ac)sonPret();else if(ac.state==='suspended')ac.resume().catch(()=>{});if(!tampon)return;const d=new DataView(b),s=d.getUint32(4,true),ts=Number(d.getBigUint64(8,true));
 if(suiv>=0){const e=s-suiv|0;if(e<0&&e>-200)return;if(e>0&&e<200)oreillePrete().trous.push([ts,Math.min(e,20)*480])}suiv=s+1;
 try{oreillePrete().decode(new EncodedAudioChunk({type:'key',timestamp:ts,data:new Uint8Array(b,16)}))}catch(e){oreille=null}}
function oreillePrete(){if(oreille&&oreille.state==='configured')return oreille;const moi=oreille=new AudioDecoder({error:()=>{if(moi===oreille)oreille=null},output:a=>{if(moi===oreille&&tampon){
   while(moi.trous.length&&moi.trous[0][0]<=a.timestamp)tampon.port.postMessage({trou:moi.trous.shift()[1]});
   const n=a.numberOfFrames,g=new Float32Array(n),d=new Float32Array(n);a.copyTo(g,{planeIndex:0,format:'f32-planar'});a.copyTo(d,{planeIndex:Math.min(1,a.numberOfChannels-1),format:'f32-planar'});tampon.port.postMessage({g,d},[g.buffer,d.buffer])}a.close()}});
 moi.trous=[];moi.configure({codec:'opus',sampleRate:48000,numberOfChannels:2});return moi}
function finSon(){suiv=-1;if(oreille&&oreille.state!=='closed')oreille.close();oreille=null;const a=ac;ac=tampon=gain=null;if(a)a.close().catch(()=>{})}
addEventListener('pointerdown',()=>{if(ac&&ac.state==='suspended')ac.resume().catch(()=>{})},true);

// ---- souris
const v=$('v'),inp=e=>assis()&&tx({type:'input',e});let kb=false,permis=false,mv=null,rx=0,ry=0,envoi=0,plus=0,echap=0,voulu=false;const bas=new Set(),locked=()=>document.pointerLockElement===v;
// (avec les bandes noires autour de l'image)
function pos(e){const r=v.getBoundingClientRect(),W=v.width,H=v.height,s=Math.min(r.width/W,r.height/H);
 return{t:'m',x:Math.min(1,Math.max(0,(e.clientX-r.left-(r.width-W*s)/2)/(W*s))),y:Math.min(1,Math.max(0,(e.clientY-r.top-(r.height-H*s)/2)/(H*s)))}}
function flush(){clearTimeout(plus);plus=0;if(mv){inp(mv);mv=null}const x=Math.trunc(rx),y=Math.trunc(ry);if(x||y){inp({t:'r',x,y});rx-=x;ry-=y}envoi=performance.now()}
// tout de suite, sans attendre l'image suivante, mais pas plus d'une fois toutes les 4 ms
function bouge(e){if(!kb)return;if(locked()){rx+=e.movementX;ry+=e.movementY}else mv=pos(e);const d=4-(performance.now()-envoi);if(d<=0)flush();else plus||=setTimeout(flush,d)}
v.addEventListener('onpointerrawupdate' in window?'pointerrawupdate':'pointermove',bouge);
v.onpointerdown=e=>{if(e.pointerType!=='mouse'||!locked())try{v.setPointerCapture(e.pointerId)}catch{}};
v.onmousedown=e=>{e.preventDefault();v.focus();if(!kb)return;if(!locked())mv=pos(e);flush();bas.add(e.button);inp({t:'b',b:e.button,d:1})};
addEventListener('mouseup',e=>{if(e.button>2)e.preventDefault();if(bas.delete(e.button)&&kb){flush();inp({t:'b',b:e.button,d:0})}});
v.addEventListener('wheel',e=>{e.preventDefault();if(kb)inp({t:'w',y:Math.round(-e.deltaY*(e.deltaMode===1?40:1.2))})},{passive:false});
$('l').onclick=async()=>{v.focus();voulu=true;try{await v.requestPointerLock({unadjustedMovement:true})}catch(e){if(e.name==='NotSupportedError')try{await v.requestPointerLock()}catch{}}};
// Echap libere la souris avant d'arriver jusqu'ici : on le passe quand meme au jeu, qui ouvre son menu
document.addEventListener('pointerlockchange',()=>{if(locked()){toast('Échap pour récupérer ta souris',2500);return}const v0=voulu;voulu=false;if(v0&&kb)setTimeout(()=>{if(document.hasFocus()&&performance.now()-echap>200){inp({t:'k',c:'Escape',d:1});inp({t:'k',c:'Escape',d:0})}},60)});
// ---- clavier
v.onkeydown=e=>{if(!kb||!e.code)return;e.preventDefault();if(e.code==='Escape')echap=performance.now();inp({t:'k',c:e.code,d:1})};v.onkeyup=e=>{if(!kb||!e.code)return;e.preventDefault();inp({t:'k',c:e.code,d:0})};
function relache(){bas.clear();mv=null;rx=ry=0;inp({t:'up'})}
v.onblur=relache;addEventListener('blur',relache);
function clavier(on,ok=permis){permis=!!ok;kb=!!on&&permis;$('k').disabled=!permis;$('k').textContent=!permis?'Clavier non autorisé':kb?'Clavier activé':'Clavier coupé';verrou()}
$('k').onclick=()=>{relache();clavier(!kb);v.focus()};
// Alt+Tab, touche Windows... : le navigateur les laisse passer s'il sait faire
function verrou(){const k=navigator.keyboard;try{plein&&kb&&assis()?k?.lock?.().catch(()=>{}):k?.unlock?.()}catch{}}
const pleinEcran=()=>tx({type:'plein_ecran',on:!plein});$('fs').onclick=()=>{pleinEcran();v.focus()};
// les raccourcis du navigateur n'ont rien a faire ici (F5 couperait tout)
addEventListener('keydown',e=>{if(e.code==='F11'){e.preventDefault();e.stopPropagation();if(!e.repeat)pleinEcran()}else if(e.code==='Escape'&&plein&&!kb&&!locked())pleinEcran();
 else if(/^F([3567]|1[02])$/.test(e.code)||(e.ctrlKey||e.metaKey)&&!e.altKey&&/^(Key[DFGHJNOPRSTUW]|Digit\d|Numpad\d|Equal|Minus|NumpadAdd|NumpadSubtract)$/.test(e.code))e.preventDefault()},true);
addEventListener('keyup',e=>{if(e.code==='F11')e.stopPropagation()},true);
addEventListener('contextmenu',e=>{if(!e.target.closest?.('input'))e.preventDefault()});addEventListener('wheel',e=>{if(e.ctrlKey)e.preventDefault()},{passive:false});
for(const t of['dragover','drop'])addEventListener(t,e=>e.preventDefault());

// ---- manette : on n'envoie que quand quelque chose change
let dernier='',lit='',had=false,ht;const dz=x=>Math.abs(x)<.06?0:Math.round(x*1000)/1000,pt=t=>document.querySelectorAll('.pt').forEach(e=>e.textContent=e.title=t),K=[...document.querySelectorAll('#pad .k')];
setInterval(()=>{if(chezHote())return;const g=[...navigator.getGamepads()].find(g=>g&&g.connected&&g.mapping==='standard')||window.tactile?.();
 if(!g){if(had){had=false;dernier='';inp({t:'gx'});B.remove('pad-ok','ok');pt('Manette débranchée')}return}
 if(!had){had=true;B.add('pad-ok','ok');pt(me&&assis()?'Manette - '+me:'Manette prête');move($('pad'),[{transform:'scale(.9)'},{transform:'none'}])}
 let b=0;g.buttons.forEach((x,i)=>{if(x.pressed&&i<17)b|=1<<i});const a=[...g.axes].slice(0,4).map(dz);
 const e={t:'g',b,l:[g.buttons[6].value,g.buttons[7].value].map(x=>Math.round(x*255)/255),a},m=JSON.stringify(e);
 if(m!==lit){lit=m;B.add('hit');clearTimeout(ht);ht=setTimeout(()=>B.remove('hit'),120);
  if(!B.contains('live')){K.forEach(e=>e.classList.toggle('d',!!(b>>e.dataset.b&1)));$('ls').setAttribute('transform',`translate(${(a[0]||0)*8} ${(a[1]||0)*8})`);$('rs').setAttribute('transform',`translate(${(a[2]||0)*8} ${(a[3]||0)*8})`);const p=roster.find(x=>x.id===you);if(p&&b)bump(SI[p.place])}}
 if(assis()&&m!==dernier){dernier=m;inp(e)}},4);
