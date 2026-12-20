//! The page the phone opens (served by `phone_link`). Pick photos or files: they wait in a tray first, as pictures
//! you can look over and take out (a mistake never leaves the phone); Send sends them, each with its own ring, and
//! Cancel stops at once. Text or a link has its own card (with Paste), and what the PC shares is listed to save.
//! Dark, one-thumb, big targets, nothing loaded from outside.

use pixo_core::loc;

/// The words of the page: (place in the template, English text looked up in the language in use).
const WORDS: &[(&str, &str)] = &[
    ("sub", "Same Wi-Fi only · nothing leaves your network"),
    ("add", "Add photos or files"),
    ("addsub", "Photos, videos, documents: anything"),
    ("ready", "Ready to send"),
    ("clear", "Clear"),
    ("send", "Send"),
    ("cancel", "Cancel"),
    ("more", "Send more"),
    ("items", "{0} items"),
    ("item1", "1 item"),
    ("sending", "Sending {0} of {1}"),
    ("allsent", "All sent"),
    ("stopped", "Stopped · the rest stayed on your phone"),
    ("retry", "Tap to try again"),
    ("textt", "Text or a link"),
    ("textph", "Paste text or a link"),
    ("paste", "Paste"),
    ("sendtext", "Send to PC"),
    ("frompc", "From your PC"),
    ("nothing", "Shared files and text appear here"),
    ("save", "Save"),
    ("long", "Text too long"),
    ("manualpaste", "Touch and hold to paste"),
    ("manualcopy", "Select the text to copy"),
    ("copy", "Copy"),
    ("copied", "Copied"),
    ("textsent", "Sent to the PC"),
    ("online", "Connected"),
    ("offline", "Can't reach the PC"),
    ("remove", "Remove"),
    ("get", "Get"),
    ("photosdate", "In Photos it's under {0}, the day it was made"),
    ("ondevice", "On your phone · tap Save"),
    ("downloaded", "Downloaded · tap Save to keep it"),
    ("again", "Didn't finish · tap Get to try again"),
];

/// Only what HTML needs, and a typographic apostrophe: these words also sit inside the script's quotes (where an
/// entity would show as written, and a plain apostrophe or a backslash would end the text).
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "\u{2019}").replace('\\', "/").replace(['\r', '\n'], " ")
}

/// The page for this PC's name. `token`: the code in the address (the page's own files are under it); `nonce`: the
/// one-time mark that lets the page's own script run and no other (see the Content-Security-Policy header). Instant.
pub fn html(pc: &str, token: &str, nonce: &str) -> String {
    let mut out = String::with_capacity(TEMPLATE.len() + 1024);
    let mut rest = TEMPLATE;
    // one pass: what's put in is never read again as a place to fill
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find("}}") else { break };
        let key = &rest[open + 2..open + close];
        match key {
            "pc" => out.push_str(&esc(pc)),
            "title" => out.push_str(&esc(&loc::tr("Send to {0}").replace("{0}", pc))),
            "base" => {
                out.push('/');
                out.push_str(token);
            }
            "nonce" => out.push_str(nonce),
            "lang" => out.push_str(loc::language()),
            "dir" => out.push_str(if loc::is_rtl() { "rtl" } else { "ltr" }),
            _ => match WORDS.iter().find(|(k, _)| *k == key) {
                Some((_, english)) => out.push_str(&esc(loc::tr(english))),
                None => out.push_str(&rest[open..open + close + 2]),
            },
        }
        rest = &rest[open + close + 2..];
    }
    out.push_str(rest);
    out
}

const TEMPLATE: &str = r###"<!doctype html>
<html lang="{{lang}}" dir="{{dir}}"><head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="theme-color" content="#130e1b">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-title" content="Pixo">
<link rel="apple-touch-icon" href="{{base}}/logo.png">
<link rel="icon" href="{{base}}/logo.png">
<title>Pixo · {{pc}}</title>
<style>
:root{--bg:#0b0911;--card:#19151f;--card2:#27202e;--pink:#ff83c2;--line:rgba(255,255,255,.07);--ink:#f5f5f7;--dim:rgba(245,245,247,.71);--faint:rgba(245,245,247,.12);--ok:#49e1b5;--bad:#ff6961;--ease:cubic-bezier(.2,.8,.2,1)}
*{box-sizing:border-box;-webkit-tap-highlight-color:transparent}
html,body{margin:0;overflow-x:hidden;background:var(--bg);color:var(--ink);font:16px/1.4 -apple-system,BlinkMacSystemFont,"SF Pro Text","Segoe UI",system-ui,sans-serif;-webkit-font-smoothing:antialiased}
main{max-width:540px;margin:0 auto;padding:calc(env(safe-area-inset-top) + 22px) 20px calc(env(safe-area-inset-bottom) + 120px)}
body{min-height:100vh;background:radial-gradient(ellipse 92% 410px at 7% -5%,#57203b80,transparent),radial-gradient(ellipse 85% 290px at 100% 23%,#36255766,transparent)}
header{display:flex;align-items:center;justify-content:space-between;gap:10px;flex-wrap:wrap}
:focus-visible{outline:2px solid var(--pink);outline-offset:4px}
.zone:focus-within,.card:focus-within{border-color:#ff83c29c}
button{cursor:pointer}button:disabled{cursor:default}
.brand strong{font-size:18px;font-weight:700;letter-spacing:-.035em;color:#ff9cca;text-shadow:0 0 10px #ff399d8c,0 0 26px #ff399d78}
.brand strong span{font-weight:500;color:#ffb1d8}
.brand{display:flex;align-items:center;gap:10px;font-size:15px;font-weight:600}
.brand img{width:34px;height:34px;border-radius:9px;display:block}
.chip{display:flex;align-items:center;gap:7px;min-height:30px;font-size:13px;color:var(--ok);transition:color .3s}
.dot{width:7px;height:7px;border-radius:4px;background:var(--ok);box-shadow:0 0 0 0 rgba(73,225,181,.5);animation:ping 2.4s var(--ease) infinite}
.chip.off{color:var(--bad)}.chip.off .dot{background:var(--bad);animation:none}
h1{font-size:clamp(24px,7vw,34px);font-weight:700;letter-spacing:-.04em;margin:32px 0 4px;overflow-wrap:anywhere}
.sub{color:var(--dim);font-size:14px;margin:0 0 22px}
.zone{position:relative;display:flex;align-items:center;gap:15px;padding:19px 16px;border-radius:23px;background:linear-gradient(117deg,#fc52812e,#9567ff24 80%);border:1px solid #ff93c128;transition:transform .2s var(--ease),background .2s}
.zone:active{transform:scale(.98);background:var(--card2)}
.zone input{position:absolute;inset:0;opacity:0;width:100%;height:100%}
.zone .ic{flex:none;width:52px;height:52px;border-radius:17px;background:linear-gradient(135deg,#ffb8d7,#f174af);color:#350c21;box-shadow:0 7px 25px #ff429322;display:grid;place-items:center}
.zone .ic svg{width:24px;height:24px}
.zone b{display:block;font-size:17px;font-weight:600}
.zone span{display:block;font-size:13px;color:var(--dim);margin-top:2px}
.tray{margin-top:22px;display:none}
.tray.on{display:block;animation:in .3s var(--ease) both}
.tray h2,.sec h2{display:flex;justify-content:space-between;align-items:baseline;font-size:13px;font-weight:600;color:var(--dim);margin:0 0 10px;letter-spacing:.01em}
.grid{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px}
.tile{position:relative;min-width:0;aspect-ratio:1;border-radius:16px;overflow:hidden;background:var(--card2);border:1px solid var(--line);animation:pop .34s var(--ease) both}
.tile img,.tile video{width:100%;height:100%;object-fit:cover;display:block}
.tile .file{position:absolute;inset:0;display:flex;flex-direction:column;justify-content:flex-end;padding:10px}
.tile .ext{position:absolute;top:10px;left:10px;font-size:11px;font-weight:700;color:var(--dim);background:var(--faint);padding:3px 7px;border-radius:7px}
.tile .fname{font-size:12px;line-height:1.25;color:var(--ink);overflow:hidden;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;word-break:break-all}
.tile .size{position:absolute;left:8px;bottom:8px;font-size:11px;font-weight:600;padding:3px 7px;border-radius:7px;background:rgba(0,0,0,.55);-webkit-backdrop-filter:blur(8px);backdrop-filter:blur(8px)}
.tile .file~.size{display:none}
.x{position:absolute;top:2px;right:2px;width:44px;height:44px;display:grid;place-items:center;border:0;background:none;padding:0}
.x i{width:26px;height:26px;border-radius:13px;background:rgba(0,0,0,.62);-webkit-backdrop-filter:blur(8px);backdrop-filter:blur(8px);display:grid;place-items:center;transition:transform .15s}
.x:active i{transform:scale(.85)}
.x svg{width:12px;height:12px}
.tile.out{animation:outk .22s ease-in both}
.veil{position:absolute;inset:0;display:grid;place-items:center;background:rgba(0,0,0,.45);opacity:0;transition:opacity .25s}
.tile.busy .veil,.tile.done .veil,.tile.bad .veil{opacity:1}
.tile.busy .x,.tile.done .x{display:none}
.ring{width:44px;height:44px;transform:rotate(-90deg)}
.ring circle{fill:none;stroke-width:3.5;stroke-linecap:round}
.ring .t{stroke:rgba(255,255,255,.22)}
.ring .p{stroke:#fff;transition:stroke-dashoffset .2s linear}
.badge{width:34px;height:34px;border-radius:17px;display:none;place-items:center;animation:pop .4s cubic-bezier(.3,1.6,.5,1) both}
.tile.done .badge{display:grid;background:var(--ok)}
.tile.bad .badge{display:grid;background:var(--bad)}
.tile.done .ring,.tile.bad .ring,.tile:not(.busy) .ring{display:none}
.badge svg{width:16px;height:16px}
.add{display:grid;place-items:center;aspect-ratio:1;border-radius:16px;border:1.5px dashed var(--faint);color:var(--dim);position:relative}
.add input{position:absolute;inset:0;opacity:0}
.add svg{width:26px;height:26px}
.sec{margin-top:25px}
.card{background:linear-gradient(130deg,#ffffff0c,#ffffff06);border:1px solid var(--line);border-radius:22px;padding:15px}
textarea{display:block;width:100%;min-height:84px;max-height:40vh;resize:vertical;caret-color:var(--pink);padding:0;background:transparent;border:0;color:var(--ink);font:inherit;outline:none}
textarea::placeholder{color:var(--dim)}
.row{display:flex;justify-content:space-between;align-items:center;gap:10px;margin-top:6px}
.btn{display:inline-flex;align-items:center;justify-content:center;gap:6px;min-height:44px;padding:0 18px;border-radius:14px;border:0;background:var(--faint);color:var(--ink);font-family:inherit;font-size:15px;font-weight:600;text-decoration:none;transition:transform .15s var(--ease),opacity .2s}
.btn:active{transform:scale(.96)}
.btn.primary{background:linear-gradient(115deg,#ffafd3,#ff80b9);color:#310c1c}
.sec h2{color:var(--ink);font-size:16px;letter-spacing:-.015em;align-items:center;gap:8px;justify-content:flex-start}
.sec h2 svg{width:19px;height:19px;color:var(--pink)}
.sec.inbox h2 svg{color:#8be7e1}
#nshared{font-size:13px;color:#8be7e1;font-variant-numeric:tabular-nums}
.card .row{border-top:1px solid var(--line);padding-top:12px}
.card .row .btn:first-child{background:none;color:var(--pink);padding-inline:6px}
.item.note{grid-template-columns:minmax(0,1fr) auto;padding:14px 13px 15px;background:linear-gradient(100deg,#81f7f512,#ffffff08)}
.note .btn{color:#9df4ef;background:#8be7e111}
.note textarea{grid-column:1/-1;min-height:0;resize:vertical;line-height:1.5;user-select:text;-webkit-user-select:text}
.note strong{font-size:13px;color:#8be7e1}
@media(max-width:365px){main{padding-inline:14px}.btn{padding-inline:12px}.zone{gap:10px;padding:14px}.zone .ic{height:42px;width:42px}.chip{font-size:12px}.brand strong{font-size:16px}.bar .in{gap:5px}.bar{padding-inline:10px}}
.btn:disabled{opacity:.35}
.list{display:flex;flex-direction:column;gap:8px}
.item{display:grid;grid-template-columns:44px 1fr auto;align-items:center;gap:12px;padding:10px 10px 10px 12px;border-radius:18px;background:var(--card);border:1px solid var(--line);animation:in .3s var(--ease) both}
.thumb{width:44px;height:44px;border-radius:12px;background:var(--faint);display:grid;place-items:center;color:var(--dim);font-size:11px;font-weight:700}
.name{font-size:15px;font-weight:500;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.meta{font-size:12px;color:var(--dim);margin-top:2px}
.empty{color:var(--dim);font-size:14px;padding:4px 2px}
.bar2{height:3px;border-radius:2px;background:var(--faint);margin-top:7px;overflow:hidden;display:none}
.bar2 i{display:block;height:100%;width:0;border-radius:2px;background:var(--ink);transition:width .2s linear}
.item.getting .bar2{display:block}
.item.got .meta{color:var(--ok)}
.item.got .btn{background:var(--ok);color:#04210d}
.bar{position:fixed;left:0;right:0;bottom:0;padding:12px 16px calc(env(safe-area-inset-bottom) + 12px);background:rgba(9,9,10,.82);-webkit-backdrop-filter:blur(20px) saturate(1.4);backdrop-filter:blur(20px) saturate(1.4);border-top:1px solid var(--line);transform:translateY(110%);transition:transform .35s var(--ease)}
.bar.on{transform:none}
.bar .in{max-width:540px;margin:0 auto;display:flex;align-items:center;gap:10px}
.bar .info{flex:1;min-width:0}
.bar .info b{display:block;font-size:15px;font-weight:600}
.bar .info span{display:block;font-size:12px;color:var(--dim)}
.prog{position:absolute;left:0;top:-1px;height:2px;width:0;background:var(--ink);transition:width .25s linear}
.toast{position:fixed;left:50%;top:calc(env(safe-area-inset-top) + 14px);transform:translate(-50%,-20px);opacity:0;background:var(--ink);color:#09090a;font-size:14px;font-weight:600;padding:10px 16px;border-radius:999px;transition:all .3s var(--ease);pointer-events:none;z-index:9}
.toast.on{opacity:1;transform:translate(-50%,0)}
@keyframes in{from{opacity:0;transform:translateY(8px)}to{opacity:1;transform:none}}
@keyframes pop{from{opacity:0;transform:scale(.85)}to{opacity:1;transform:scale(1)}}
@keyframes outk{to{opacity:0;transform:scale(.8)}}
@keyframes ping{0%{box-shadow:0 0 0 0 rgba(73,225,181,.45)}70%,100%{box-shadow:0 0 0 7px rgba(73,225,181,0)}}
@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}
</style></head>
<body><main>
<header><div class="brand"><img src="{{base}}/logo.png" alt=""><strong dir="ltr">Pixo <span>by Prism</span></strong></div><div class="chip" id="chip" role="status"><span class="dot"></span><span id="chipt">{{online}}</span></div></header>
<h1>{{title}}</h1>
<p class="sub">{{sub}}</p>
<label class="zone"><div class="ic"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg></div><div><b>{{add}}</b><span>{{addsub}}</span></div><input type="file" multiple class="pick"></label>
<div class="tray" id="tray"><h2><span>{{ready}}</span><span id="count"></span></h2><div class="grid" id="grid"></div></div>
<div class="sec"><h2><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 8V5h16v3M12 5v14m-4 0h8"/></svg><label for="text">{{textt}}</label></h2><div class="card"><textarea dir="auto" id="text" placeholder="{{textph}}"></textarea>
<div class="row"><button class="btn" id="paste">{{paste}}</button><button class="btn primary" id="tsend">{{sendtext}}</button></div></div></div>
<div class="sec inbox"><h2><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M12 3v12m-5-5 5 5 5-5M4 15v5h16v-5"/></svg>{{frompc}} <span id="nshared"></span></h2><div class="list" id="shared"><div class="empty">{{nothing}}</div></div></div>
</main>
<div class="bar" id="bar"><div class="prog" id="prog"></div><div class="in"><div class="info"><b id="bart"></b><span id="bars"></span></div><button class="btn" id="clear">{{clear}}</button><button class="btn primary" id="go">{{send}}</button></div></div>
<div class="toast" id="toast" role="status"></div>
<script nonce="{{nonce}}">
const base=location.pathname.replace(/\/$/,''),$=s=>document.querySelector(s);
const okSvg='<svg viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>';
const badSvg='<svg viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round"><path d="M12 7v6M12 17h.01"/></svg>';
const xSvg='<svg viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>';
const C=2*Math.PI*18;
function size(n){if(n<1024)return n+' B';if(n<1048576)return (n/1024).toFixed(0)+' KB';if(n<1073741824)return (n/1048576).toFixed(1)+' MB';return (n/1073741824).toFixed(2)+' GB'}
function esc(s){return s.replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]))}
function toast(t){const e=$('#toast');e.textContent=t;e.classList.add('on');clearTimeout(e._t);e._t=setTimeout(()=>e.classList.remove('on'),1700)}
let items=[],state='idle',xhr=null,cur=-1;
document.addEventListener('change',e=>{if(!e.target.classList.contains('pick'))return;for(const f of e.target.files)add(f);e.target.value='';paint()});
function add(f){if(state==='done'){items=[];$('#grid').innerHTML='';state='idle'}
 const it={f,el:document.createElement('div'),st:'ready'};it.el.className='tile';
 const ext=(f.name.split('.').pop()||'').slice(0,5).toUpperCase();
 let face;if(f.type.startsWith('image/')){face='<img alt="" src="'+URL.createObjectURL(f)+'">'}
 else if(f.type.startsWith('video/')){face='<video muted playsinline preload="metadata" src="'+URL.createObjectURL(f)+'#t=0.1"></video>'}
 else{face='<div class="file"><span class="ext">'+esc(ext||'FILE')+'</span><div class="fname">'+esc(f.name)+'</div></div>'}
 it.el.innerHTML=face+'<span class="size">'+size(f.size)+'</span><div class="veil"><svg class="ring" viewBox="0 0 44 44"><circle class="t" cx="22" cy="22" r="18"/><circle class="p" cx="22" cy="22" r="18" stroke-dasharray="'+C+'" stroke-dashoffset="'+C+'"/></svg><span class="badge"></span></div><button class="x" aria-label="{{remove}}"><i>'+xSvg+'</i></button>';
 it.el.querySelector('.x').onclick=e=>{e.preventDefault();if(state==='sending')return;it.el.classList.add('out');setTimeout(()=>{it.el.remove();items=items.filter(x=>x!==it);paint()},200)};
 it.el.querySelector('.veil').onclick=()=>{if(it.st==='bad'&&state!=='sending'){it.st='ready';it.el.classList.remove('bad');paint()}};
 const addTile=$('#grid .add');$('#grid').insertBefore(it.el,addTile);items.push(it)}
function ensureAdd(){if($('#grid .add'))return;const a=document.createElement('label');a.className='add';a.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg><input type="file" multiple class="pick">';$('#grid').appendChild(a)}
function paint(){const n=items.length,total=items.reduce((s,i)=>s+i.f.size,0);
 $('#tray').classList.toggle('on',n>0);$('#bar').classList.toggle('on',n>0);
 if(n>0&&state!=='sending')ensureAdd();const a=$('#grid .add');if(a)a.style.display=state==='sending'?'none':'';
 $('#count').textContent=n?(n===1?'{{item1}}':'{{items}}'.replace('{0}',n))+' · '+size(total):'';
 const go=$('#go'),clr=$('#clear');
 if(state==='sending'){const sent=items.filter(i=>i.st==='done').length;$('#bart').textContent='{{sending}}'.replace('{0}',Math.min(sent+1,n)).replace('{1}',n);go.textContent='{{cancel}}';clr.style.display='none'}
 else if(state==='done'){const bad=items.filter(i=>i.st==='bad').length;$('#bart').textContent=bad?'{{stopped}}':'{{allsent}}';$('#bars').textContent=size(total);go.textContent=bad?'{{send}}':'{{more}}';clr.style.display=bad?'':'none'}
 else{const waiting=items.filter(i=>i.st!=='done');$('#bart').textContent=(n===1?'{{item1}}':'{{items}}'.replace('{0}',n));$('#bars').textContent=size(total);go.textContent='{{send}}';clr.style.display=''}}
$('#clear').onclick=()=>{if(state==='sending')return;items.forEach(i=>i.el.remove());items=[];state='idle';$('#prog').style.width='0';paint()};
$('#go').onclick=()=>{if(state==='sending'){state='done';if(xhr)xhr.abort();items.forEach(i=>{if(i.st!=='done'){i.st='bad';i.el.classList.remove('busy');i.el.classList.add('bad');i.el.querySelector('.badge').innerHTML=badSvg}});paint();return}
 if(state==='done'&&!items.some(i=>i.st==='bad')){items.forEach(i=>i.el.remove());items=[];state='idle';$('#prog').style.width='0';paint();document.querySelector('.zone input').click();return}
 items.forEach(i=>{if(i.st==='bad'){i.st='ready';i.el.classList.remove('bad')}});state='sending';paint();next()};
function next(){if(state!=='sending')return;const it=items.find(i=>i.st==='ready');if(!it){state='done';paint();if(!items.some(i=>i.st==='bad'))toast('{{allsent}}');return}
 it.st='busy';it.el.classList.add('busy');const p=it.el.querySelector('.p');
 xhr=new XMLHttpRequest();xhr.open('POST',base+'/up?n='+encodeURIComponent(it.f.name)+'&t='+(it.f.lastModified||0));
 const total=items.reduce((s,i)=>s+i.f.size,0),before=items.filter(i=>i.st==='done').reduce((s,i)=>s+i.f.size,0);
 xhr.upload.onprogress=e=>{if(!e.lengthComputable)return;const k=e.loaded/e.total;p.style.strokeDashoffset=C*(1-k);$('#bars').textContent=Math.round(k*100)+'% · '+size(it.f.size);$('#prog').style.width=((before+e.loaded)/Math.max(1,total)*100).toFixed(1)+'%'};
 xhr.onload=()=>{if(xhr.status===200){it.st='done';it.el.classList.remove('busy');it.el.classList.add('done');it.el.querySelector('.badge').innerHTML=okSvg}else fail()};
 xhr.onerror=fail;xhr.onabort=()=>{};function fail(){if(state!=='sending')return;it.st='bad';it.el.classList.remove('busy');it.el.classList.add('bad');it.el.querySelector('.badge').innerHTML=badSvg;$('#bars').textContent='{{retry}}'}
 xhr.onloadend=()=>{xhr=null;paint();next()};xhr.send(it.f)}
const draft=$('#text'),submit=$('#tsend');
let sendingText=false;
function checkText(){submit.disabled=sendingText||!draft.value.trim()}
draft.oninput=checkText;checkText();
$('#paste').onclick=async()=>{try{const text=await navigator.clipboard.readText();draft.setRangeText(text,draft.selectionStart,draft.selectionEnd,'end');checkText()}catch{toast('{{manualpaste}}')}draft.focus()};
$('#tsend').onclick=async()=>{const v=draft.value;if(!v.trim()||sendingText)return;sendingText=true;checkText();
 try{const r=await fetch(base+'/text',{method:'POST',body:v});if(r.status===413){toast('{{long}}');return}if(!r.ok)throw 0;if(draft.value===v)draft.value='';online(true);toast('{{textsent}}')}catch{online(false);toast('{{offline}}')}finally{sendingText=false;checkText()}};
function online(on){$('#chip').classList.toggle('off',!on);$('#chipt').textContent=on?'{{online}}':'{{offline}}'}
// from the PC: each row kept as it is between polls (a download in progress never gets redrawn away)
const rows=new Map();
const MIME={jpg:'image/jpeg',jpeg:'image/jpeg',png:'image/png',gif:'image/gif',webp:'image/webp',heic:'image/heic',mp4:'video/mp4',m4v:'video/mp4',mov:'video/quicktime',webm:'video/webm',mp3:'audio/mpeg',m4a:'audio/mp4',wav:'audio/wav',pdf:'application/pdf',zip:'application/zip',txt:'text/plain'};
function shareRow(it){const el=document.createElement('div');el.className='item';const ext=it.file?(it.name.split('.').pop()||'').slice(0,4).toUpperCase():'TXT';
 el.innerHTML='<div class="thumb">'+esc(ext)+'</div><div style="min-width:0"><div class="name">'+esc(it.name)+'</div><div class="meta">'+(it.file?size(it.size):'')+'</div><div class="bar2"><i></i></div></div><button class="btn'+(it.file?' primary':'')+'">'+(it.file?'{{get}}':'{{copy}}')+'</button>';
 const btn=el.querySelector('button'),meta=el.querySelector('.meta'),fill=el.querySelector('.bar2 i');
 if(!it.file){
  el.classList.add('note');
  const label=document.createElement('strong'),body=document.createElement('textarea');
  label.textContent='{{textt}}';body.readOnly=true;body.value=it.text;body.dir='auto';
  body.setAttribute('aria-label','{{frompc}}');body.rows=Math.min(7,Math.max(2,it.text.split('\n').length,Math.ceil(it.text.length/34)));
  el.replaceChildren(label,btn,body);
  // LAN HTTP often has no Clipboard API. Leave the actual text selected if native copy is unavailable.
  btn.onclick=async()=>{
   try{await navigator.clipboard.writeText(it.text)}catch{
    body.focus();body.select();body.setSelectionRange(0,body.value.length);
    try{if(!document.execCommand('copy'))throw 0}catch{toast('{{manualcopy}}');return}
   }
   toast('{{copied}}')
  };
  return el
 }
 let file=null,busy=false;
 btn.onclick=async()=>{if(busy)return;if(file){save(file,it.made);return}
  // very big files: straight to Safari's own download (the page would have to hold it all)
  if(it.size>700*1048576){location.href=base+'/f/'+it.id;return}
  busy=true;el.classList.add('getting');btn.disabled=true;btn.textContent='0%';
  try{const r=await fetch(base+'/f/'+it.id,{cache:'no-store'});if(!r.ok||!r.body)throw 0;
   const total=+r.headers.get('Content-Length')||it.size,rd=r.body.getReader(),parts=[];let got=0;
   for(;;){const {done,value}=await rd.read();if(done)break;parts.push(value);got+=value.length;const k=got/Math.max(1,total);fill.style.width=(k*100).toFixed(1)+'%';btn.textContent=Math.round(k*100)+'%';meta.textContent=size(got)+' / '+size(total)}
   if(got<total)throw 0;
   const ext2=(it.name.split('.').pop()||'').toLowerCase();file=new File(parts,it.name,{type:MIME[ext2]||'application/octet-stream'});
   el.classList.remove('getting');el.classList.add('got');btn.disabled=false;btn.textContent='{{save}}';meta.textContent='{{ondevice}} · '+size(total);toast('{{downloaded}}')}
  catch{el.classList.remove('getting');btn.disabled=false;btn.textContent='{{get}}';fill.style.width='0';meta.textContent='{{again}}';online(false)}
  busy=false};
 return el}
async function save(file,made){
 try{if(navigator.canShare&&navigator.canShare({files:[file]})){await navigator.share({files:[file]});
  if(made&&/^(image|video)\//.test(file.type)){const d=new Date(made),today=new Date();if(d.toDateString()!==today.toDateString())toast('{{photosdate}}'.replace('{0}',d.toLocaleDateString(undefined,{day:'numeric',month:'short',year:d.getFullYear()===today.getFullYear()?undefined:'numeric'})))}
  return}}catch(e){if(e&&e.name==='AbortError')return}
 const a=document.createElement('a');a.href=URL.createObjectURL(file);a.download=file.name;document.body.appendChild(a);a.click();a.remove()}
async function poll(){try{const r=await fetch(base+'/shared',{cache:'no-store'});if(!r.ok)throw 0;online(true);const list=await r.json(),box=$('#shared');
 $('#nshared').textContent=list.length||'';
 const ids=new Set(list.map(i=>i.id));for(const [id,el] of rows)if(!ids.has(id)){el.remove();rows.delete(id)}
 for(const it of list.slice().reverse())if(!rows.has(it.id)){const el=shareRow(it);rows.set(it.id,el);box.prepend(el)}
 const empty=box.querySelector('.empty');if(list.length&&empty)empty.remove();if(!list.length&&!empty)box.innerHTML='<div class="empty">{{nothing}}</div>'}
 catch{online(false)}setTimeout(poll,2500)}
poll();
</script></body></html>"###;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_is_filled_and_escaped() {
        let page = html("DESK<&>'\"", "0123456789abcdef", "n0nce");
        assert!(page.contains("by Prism"));
        assert!(page.contains("body.value=it.text") && page.contains("fetch(base+'/text'"));
        assert!(!page.contains("{{"), "nothing left to fill");
        assert!(page.contains("<title>Pixo · DESK&lt;&amp;&gt;\u{2019}&quot;</title>"));
        assert!(page.contains("<h1>Send to DESK&lt;&amp;&gt;\u{2019}&quot;</h1>"));
        assert!(page.contains(r#"<script nonce="n0nce">"#) && page.matches("<script").count() == 1);
        assert_eq!(page.matches(r#""/0123456789abcdef/logo.png""#).count(), 3, "the logo is asked for under the code");
        assert!(page.contains(r#"<html lang="en" dir="ltr">"#));
        // nothing is loaded from outside
        assert!(!page.contains("http://") && !page.contains("https://") && !page.contains("//cdn"));
    }

    #[test]
    fn words_cannot_break_out_of_the_script() {
        assert_eq!(esc("it's <b>\"x\"</b> & \\ \n"), "it\u{2019}s &lt;b&gt;&quot;x&quot;&lt;/b&gt; &amp; /  ");
        for (key, english) in WORDS {
            assert!(TEMPLATE.contains(&format!("{{{{{key}}}}}")), "{key} is used");
            assert!(!english.is_empty());
        }
    }
}
