//! Cafe phase 4: kitchen screen (KDS, tablet browser) and "Buyurtmangiz tayyor" board (TV / second monitor),
//! served as plain browser pages by the kassa's Wi-Fi server. No phone token here: each screen has its own per-shop
//! secret in the URL (`?k=...`, settings `cafe_kds_key` / `cafe_board_key`, shown on the cafe setup screen). The board
//! key only reads; the KDS key also writes (strike a line, "Tayyor", "Berildi", "Qaytarish").
//!
//! Routes (404 for every one of them while the module is off or the business type is shop; checked BEFORE the key):
//! - `GET  /cafe/kds?k=`               the kitchen page (HTML)
//! - `GET  /cafe/kds/data?k=`          `{"tickets":[...],"ready":[...],"late_sec":900}` (see `cafe::prep::KdsView`;
//!                                      cards cooking `late_sec` or longer turn red, amber from 2/3 of it)
//! - `POST /cafe/kds/strike?k=&t=&i=`  toggles line `i` of ticket `t`
//! - `POST /cafe/kds/ready?k=&t=`      cooking -> ready
//! - `POST /cafe/kds/undo?k=&t=`       ready -> cooking
//! - `POST /cafe/kds/served?k=&t=`     ready -> served (every ready ticket of that order)
//! - `GET  /cafe/board?k=`             the board page (HTML)
//! - `GET  /cafe/board/data?k=`        `{"store":"..","cooking":[12,14],"ready":[11],"delivery":[14]}` (delivery = numbers
//!   of delivery orders, marked "YETKAZISH" on the board; the address is never shown there)
//!
//! Action answers: `{"ok":true}` or `{"ok":false}` (not allowed in the current status). A wrong key is 403 and counts
//! as a failed auth attempt of that IP (same limiter as the phone API).
#![allow(unused_imports)]
use super::*;
use crate::cafe::features::CafeFeatures;
use crate::cafe::prep::PrepAction;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScreenResponse {
    pub code: u16,
    pub reason: &'static str,
    pub content_type: &'static str,
    pub body: String,
    /// The key was missing or wrong (the caller records a failed attempt).
    pub bad_key: bool,
}

const CT_JSON: &str = "application/json; charset=utf-8";
const CT_HTML: &str = "text/html; charset=utf-8";
const CT_TEXT: &str = "text/plain; charset=utf-8";

impl ScreenResponse {
    fn new(code: u16, reason: &'static str, content_type: &'static str, body: String) -> Self {
        ScreenResponse { code, reason, content_type, body, bad_key: false }
    }
    fn json(body: String) -> Self {
        Self::new(200, "OK", CT_JSON, body)
    }
    fn not_found() -> Self {
        Self::new(404, "Not Found", CT_TEXT, "Topilmadi".into())
    }
    fn internal(err: impl std::fmt::Display) -> Self {
        warn!(error = %err, "Oshxona ekrani so'rovida xato");
        Self::new(500, "Internal Server Error", CT_JSON, r#"{"error":"internal"}"#.into())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Kds,
    Board,
}

/// Routes one `/cafe/...` request at the current time.
pub(crate) fn route_screen_request(method: &str, path: &str, query: &str, db: &Database) -> ScreenResponse {
    route_screen_request_at(method, path, query, db, &now_iso())
}

/// [`route_screen_request`] at `now` (RFC3339; tests).
pub(crate) fn route_screen_request_at(method: &str, path: &str, query: &str, db: &Database, now: &str) -> ScreenResponse {
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    let (screen, rest) = if let Some(r) = path.strip_prefix("/cafe/kds") {
        (Screen::Kds, r)
    } else if let Some(r) = path.strip_prefix("/cafe/board") {
        (Screen::Board, r)
    } else {
        return ScreenResponse::not_found();
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return ScreenResponse::not_found();
    }
    let f = CafeFeatures::load(db);
    let on = f.is_cafe()
        && match screen {
            Screen::Kds => f.kds,
            Screen::Board => f.order_board,
        };
    if !on {
        return ScreenResponse::not_found();
    }

    let q = parse_query_params(query);
    let given = q.get("k").map(|s| s.trim()).unwrap_or("");
    let (kds_key, board_key) = match db.cafe_screen_keys() {
        Ok(k) => k,
        Err(err) => return ScreenResponse::internal(err),
    };
    let expected = match screen {
        Screen::Kds => kds_key,
        Screen::Board => board_key,
    };
    if given.is_empty() || expected.is_empty() || !constant_time_eq(given.as_bytes(), expected.as_bytes()) {
        let mut r = ScreenResponse::new(403, "Forbidden", CT_TEXT, "Kalit noto'g'ri yoki eskirgan. Kassadagi manzilni qayta oching.".into());
        r.bad_key = true;
        return r;
    }

    let method = method.to_ascii_uppercase();
    match (screen, method.as_str(), rest) {
        (Screen::Kds, "GET", "") => ScreenResponse::new(200, "OK", CT_HTML, KDS_HTML.to_string()),
        (Screen::Board, "GET", "") => ScreenResponse::new(200, "OK", CT_HTML, BOARD_HTML.to_string()),
        (Screen::Kds, "GET", "/data") => match db.cafe_prep_kds(now) {
            Ok(view) => match serde_json::to_string(&view) {
                Ok(s) => ScreenResponse::json(s),
                Err(err) => ScreenResponse::internal(err),
            },
            Err(err) => ScreenResponse::internal(err),
        },
        (Screen::Board, "GET", "/data") => match db.cafe_prep_board(now) {
            Ok(view) => {
                let store = db.get_setting("store_name").ok().flatten().unwrap_or_default();
                ScreenResponse::json(
                    serde_json::json!({"store": store.trim(), "cooking": view.cooking, "ready": view.ready, "delivery": view.delivery})
                        .to_string(),
                )
            }
            Err(err) => ScreenResponse::internal(err),
        },
        (Screen::Kds, "POST", action @ ("/strike" | "/ready" | "/undo" | "/served")) => {
            let ticket = q.get("t").map(|s| s.trim()).unwrap_or("");
            if ticket.is_empty() {
                return ScreenResponse::new(400, "Bad Request", CT_JSON, r#"{"error":"t required"}"#.into());
            }
            let res = match action {
                "/strike" => match q.get("i").and_then(|s| s.trim().parse::<usize>().ok()) {
                    Some(i) => db.cafe_prep_toggle_strike(ticket, i),
                    None => return ScreenResponse::new(400, "Bad Request", CT_JSON, r#"{"error":"i required"}"#.into()),
                },
                "/ready" => db.cafe_prep_ticket_action(ticket, PrepAction::Ready),
                "/undo" => db.cafe_prep_ticket_action(ticket, PrepAction::Undo),
                _ => db.cafe_prep_ticket_action(ticket, PrepAction::Served),
            };
            match res {
                Ok(ok) => ScreenResponse::json(serde_json::json!({ "ok": ok }).to_string()),
                Err(err) => ScreenResponse::internal(err),
            }
        }
        (Screen::Kds, _, "" | "/data" | "/strike" | "/ready" | "/undo" | "/served") | (Screen::Board, _, "" | "/data") => {
            ScreenResponse::new(405, "Method Not Allowed", CT_TEXT, "Method not allowed".into())
        }
        _ => ScreenResponse::not_found(),
    }
}

/// Serves a `/cafe/...` request (called by the connection handler before the Bearer check).
pub(crate) async fn serve_screen_request(
    stream: &mut TcpStream,
    peer_ip: IpAddr,
    method: &str,
    path: &str,
    query: &str,
    db: &Database,
) -> std::io::Result<()> {
    if auth_is_blocked(peer_ip) {
        let r = ScreenResponse::new(429, "Too Many Requests", CT_TEXT, "Juda ko'p noto'g'ri urinish. 1 daqiqa kuting.".into());
        return write_screen_response(stream, &r).await;
    }
    let (m, p, q, d) = (method.to_string(), path.to_string(), query.to_string(), db.clone());
    let resp = match tokio::task::spawn_blocking(move || route_screen_request(&m, &p, &q, &d)).await {
        Ok(r) => r,
        Err(err) => ScreenResponse::internal(err),
    };
    if resp.bad_key {
        auth_record_failure(peer_ip);
    }
    write_screen_response(stream, &resp).await
}

async fn write_screen_response(stream: &mut TcpStream, r: &ScreenResponse) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {} {}\r\n\
         Content-Type: {}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\n\
         Connection: close\r\n\r\n",
        r.code,
        r.reason,
        r.content_type,
        r.body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(r.body.as_bytes()).await
}

/// Kitchen screen. Plain ES5 (old Android tablets), no external files: the cafe may have no internet.
pub(crate) const KDS_HTML: &str = r##"<!DOCTYPE html>
<html lang="uz"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,user-scalable=no">
<title>Oshxona ekrani</title>
<style>
html,body{margin:0;padding:0;background:#09090B;color:#F4F4F5;font-family:Arial,Helvetica,sans-serif;-webkit-user-select:none;user-select:none}
#top{height:56px;line-height:56px;padding:0 16px;background:#000;border-bottom:3px solid #F97316;font-size:24px;font-weight:bold}
#top .r{float:right;font-size:22px}
#msg{display:none;background:#EF4444;color:#fff;font-size:20px;padding:10px 16px;font-weight:bold}
#cards{padding:8px 8px 120px 8px}
.card{display:inline-block;vertical-align:top;width:300px;margin:8px;background:#18181B;border-radius:12px;border-top:12px solid #10B981;overflow:hidden}
.card.amber{border-top-color:#F59E0B}.card.red{border-top-color:#EF4444}
.hd{padding:10px 14px 6px 14px;border-bottom:1px solid #27272A}
.no{font-size:36px;font-weight:bold}
.tm{float:right;font-size:26px;font-weight:bold;margin-top:6px}
.amber .tm{color:#F59E0B}.red .tm{color:#EF4444}
.ty{font-size:16px;font-weight:bold;color:#A1A1AA;margin-top:2px}
.ex{display:inline-block;background:#F97316;color:#000;font-size:15px;font-weight:bold;padding:2px 8px;border-radius:6px;margin-left:6px}
.dl{display:inline-block;vertical-align:middle;font-style:normal;background:#3B82F6;color:#fff;font-size:15px;font-weight:bold;padding:2px 8px;border-radius:6px;margin-left:6px}
.ln{padding:12px 14px;font-size:24px;font-weight:bold;border-bottom:1px solid #27272A;cursor:pointer}
.ln .q{display:inline-block;min-width:44px;color:#F97316}
.ln.mod{padding:6px 14px 6px 58px;font-size:19px;color:#D4D4D8}
.ln .nt{display:block;font-size:18px;color:#FBBF24;margin-top:4px}
.ln .cp{display:block;font-size:19px;color:#D4D4D8;padding-left:44px;margin-top:2px}
.ln.st{text-decoration:line-through;opacity:.35}
.on{padding:10px 14px;font-size:18px;color:#FBBF24;font-weight:bold}
.btn{display:block;margin:10px;height:64px;line-height:64px;text-align:center;border-radius:10px;background:#10B981;color:#fff;font-size:26px;font-weight:bold;cursor:pointer}
#empty{display:none;text-align:center;font-size:28px;color:#71717A;padding-top:120px}
#ready{position:fixed;left:0;right:0;bottom:0;min-height:76px;background:#000;border-top:3px solid #10B981;padding:6px 8px;white-space:nowrap;overflow-x:auto}
#ready .lb{display:inline-block;vertical-align:middle;font-size:20px;font-weight:bold;color:#10B981;margin:0 10px}
.chip{display:inline-block;vertical-align:middle;background:#18181B;border-radius:10px;margin:4px;padding:4px}
.chip b{display:inline-block;font-size:26px;padding:0 10px;vertical-align:middle}
.chip span{display:inline-block;vertical-align:middle;height:52px;line-height:52px;padding:0 14px;border-radius:8px;font-size:18px;font-weight:bold;cursor:pointer;margin-left:4px}
.sv{background:#10B981;color:#fff}.ud{background:#3F3F46;color:#fff}
</style></head>
<body>
<div id="top"><span class="r" id="clock"></span>OSHXONA <span id="cnt"></span></div>
<div id="msg"></div>
<div id="cards"></div>
<div id="empty">Hozircha buyurtma yo'q</div>
<div id="ready"></div>
<script>
(function(){
var K=(function(){var m=/[?&]k=([^&#]+)/.exec(location.search);return m?decodeURIComponent(m[1]):'';})();
var AMBER=10*60,RED=15*60;
function late(sec){if(sec>=60){RED=sec;AMBER=Math.floor(sec*2/3);}}
var base={},sig='',lastOk=new Date().getTime(),busy=false;
function $(id){return document.getElementById(id);}
function esc(s){return String(s==null?'':s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');}
function req(method,path,cb){
  var x=new XMLHttpRequest();
  x.open(method,path+(path.indexOf('?')<0?'?':'&')+'k='+encodeURIComponent(K),true);
  x.onreadystatechange=function(){
    if(x.readyState!==4)return;
    var d=null;
    if(x.status===200){try{d=JSON.parse(x.responseText);}catch(e){d=null;}}
    cb(x.status,d);
  };
  try{x.send(null);}catch(e){cb(0,null);}
}
function fmt(sec){sec=Math.max(0,Math.floor(sec));var m=Math.floor(sec/60),s=sec%60;return m+':'+(s<10?'0':'')+s;}
function cls(sec){return sec>=RED?'red':(sec>=AMBER?'amber':'');}
function msg(t){var e=$('msg');if(t){e.innerHTML=esc(t);e.style.display='block';}else{e.style.display='none';}}
function render(d){
  var h=[],i,j,k,t,l;
  for(i=0;i<d.tickets.length;i++){
    t=d.tickets[i];
    h.push('<div class="card '+cls(t.age_sec)+'" id="c_'+esc(t.id)+'"><div class="hd"><span class="tm" id="t_'+esc(t.id)+'">'+fmt(t.age_sec)+'</span>');
    h.push('<div class="no">'+esc(t.heading)+(t.delivery?'<i class="dl">YETKAZISH</i>':'')+(t.extra?'<span class="ex">+ QO\'SHIMCHA</span>':'')+'</div>');
    h.push('<div class="ty">'+esc(t.type_label)+(t.table&&t.order_no>0?' &middot; Stol '+esc(t.table):'')+'</div></div>');
    for(j=0;j<t.lines.length;j++){
      l=t.lines[j];
      h.push('<div class="ln'+(l.modifier?' mod':'')+(l.struck?' st':'')+'" data-act="strike" data-t="'+esc(t.id)+'" data-i="'+l.i+'">');
      if(l.modifier){h.push('+ '+esc(l.name)+' x'+l.qty);}else{h.push('<span class="q">'+l.qty+'&times;</span> '+esc(l.name));}
      if(l.note){h.push('<span class="nt">! '+esc(l.note)+'</span>');}
      if(l.components){for(k=0;k<l.components.length;k++){h.push('<span class="cp">- '+esc(l.components[k].name)+' x'+l.components[k].qty+'</span>');}}
      h.push('</div>');
    }
    if(t.note){h.push('<div class="on">Izoh: '+esc(t.note)+'</div>');}
    h.push('<div class="btn" data-act="ready" data-t="'+esc(t.id)+'">TAYYOR</div></div>');
  }
  $('cards').innerHTML=h.join('');
  $('empty').style.display=d.tickets.length?'none':'block';
  $('cnt').innerHTML=d.tickets.length?'&middot; '+d.tickets.length+' ta':'';
  var r=[];
  if(d.ready.length){
    r.push('<span class="lb">TAYYOR:</span>');
    for(i=0;i<d.ready.length;i++){
      t=d.ready[i];
      r.push('<span class="chip"><b>'+esc(t.heading)+(t.delivery?'<i class="dl">YETKAZISH</i>':'')+'</b><span class="sv" data-act="served" data-t="'+esc(t.id)+'">Berildi</span><span class="ud" data-act="undo" data-t="'+esc(t.id)+'">Qaytarish</span></span>');
    }
  }
  $('ready').innerHTML=r.join('');
  $('ready').style.display=d.ready.length?'block':'none';
}
function signature(d){
  var s=[],i,j,t;
  for(i=0;i<d.tickets.length;i++){t=d.tickets[i];s.push(t.id);for(j=0;j<t.lines.length;j++){if(t.lines[j].struck)s.push(j);}}
  s.push('|');
  for(i=0;i<d.ready.length;i++){s.push(d.ready[i].id);}
  return s.join(',');
}
function poll(){
  if(busy)return;
  busy=true;
  req('GET','/cafe/kds/data',function(st,d){
    busy=false;
    if(st===200&&d&&d.tickets){
      lastOk=new Date().getTime();msg('');
      if(d.late_sec){late(d.late_sec);}
      var now=new Date().getTime(),i;
      base={};
      for(i=0;i<d.tickets.length;i++){base[d.tickets[i].id]=now-d.tickets[i].age_sec*1000;}
      var s=signature(d);
      if(s!==sig){sig=s;render(d);}
      tick();
    }else if(st===403||st===404){
      msg(st===403?'Kalit noto\'g\'ri yoki eskirgan: kassadagi yangi manzilni oching':'Oshxona ekrani moduli o\'chiq (kassada yoqing)');
    }
  });
}
function tick(){
  var now=new Date().getTime(),id,e,c,sec;
  for(id in base){
    if(!base.hasOwnProperty(id))continue;
    sec=(now-base[id])/1000;
    e=$('t_'+id);if(e){e.innerHTML=fmt(sec);}
    c=$('c_'+id);if(c){c.className='card '+cls(sec);}
  }
  var d=new Date(),m=d.getMinutes();
  $('clock').innerHTML=d.getHours()+':'+(m<10?'0':'')+m;
  if(now-lastOk>10000){msg('Kassa bilan aloqa yo\'q. Wi-Fi ni tekshiring...');}
}
function act(a,t,i){
  var p='/cafe/kds/'+a+'?t='+encodeURIComponent(t)+(a==='strike'?'&i='+i:'');
  req('POST',p,function(){sig='';poll();});
}
document.onclick=function(ev){
  ev=ev||window.event;
  var el=ev.target||ev.srcElement;
  while(el&&el.getAttribute&&!el.getAttribute('data-act')){el=el.parentNode;}
  if(!el||!el.getAttribute)return;
  var a=el.getAttribute('data-act'),t=el.getAttribute('data-t');
  if(!a||!t)return;
  if(a==='strike'){el.className=el.className.indexOf(' st')>=0?el.className.replace(' st',''):el.className+' st';}
  if(a==='ready'||a==='served'){var c=$('c_'+t);if(c){c.style.opacity='0.3';}el.style.opacity='0.3';}
  act(a,t,el.getAttribute('data-i'));
};
poll();
setInterval(poll,2000);
setInterval(tick,1000);
})();
</script>
</body></html>
"##;

/// "Buyurtmangiz tayyor" board. Read-only, plain ES5 (TV browsers), no external files.
pub(crate) const BOARD_HTML: &str = r##"<!DOCTYPE html>
<html lang="uz"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Buyurtmangiz tayyor</title>
<style>
html,body{margin:0;padding:0;height:100%;background:#09090B;color:#fff;font-family:Arial,Helvetica,sans-serif;overflow:hidden}
#top{height:72px;line-height:72px;padding:0 24px;background:#000;font-size:30px;font-weight:bold}
#top .r{float:right}
#msg{display:none;position:absolute;left:0;right:0;bottom:0;background:#EF4444;font-size:24px;padding:12px 24px;font-weight:bold}
#snd{display:none;position:absolute;right:16px;bottom:16px;background:#27272A;color:#A1A1AA;font-size:18px;padding:10px 16px;border-radius:10px}
.col{position:absolute;top:72px;bottom:0;overflow:hidden}
#cl{left:0;width:42%;border-right:4px solid #27272A}
#cr{right:0;width:58%}
.h{height:84px;line-height:84px;text-align:center;font-size:40px;font-weight:bold;color:#000}
#cl .h{background:#F59E0B}#cr .h{background:#10B981}
.ns{padding:16px;text-align:center}
.n{display:inline-block;margin:10px;padding:0 18px;border-radius:14px;font-weight:bold}
#cl .n{font-size:56px;font-size:6vw;color:#FBBF24;background:#18181B;min-width:120px}
#cr .n{font-size:84px;font-size:9vw;color:#fff;background:#065F46;min-width:180px}
.n i{display:block;font-style:normal;font-size:22px;font-size:2vw;letter-spacing:1px;color:#BFDBFE;margin-top:-4px;padding-bottom:8px}
#cr .n.new{background:#10B981;-webkit-animation:bl 1s step-start infinite;animation:bl 1s step-start infinite}
@-webkit-keyframes bl{50%{opacity:.35}}
@keyframes bl{50%{opacity:.35}}
</style></head>
<body>
<div id="top"><span class="r" id="clock"></span><span id="store">Buyurtmangiz tayyor</span></div>
<div class="col" id="cl"><div class="h">Tayyorlanmoqda</div><div class="ns" id="cook"></div></div>
<div class="col" id="cr"><div class="h">Tayyor</div><div class="ns" id="rdy"></div></div>
<div id="snd">Ovoz uchun ekranga bir marta bosing</div>
<div id="msg"></div>
<script>
(function(){
var K=(function(){var m=/[?&]k=([^&#]+)/.exec(location.search);return m?decodeURIComponent(m[1]):'';})();
var seen=null,fresh={},lastOk=new Date().getTime(),busy=false,ctx=null;
var AC=window.AudioContext||window.webkitAudioContext;
function $(id){return document.getElementById(id);}
function esc(s){return String(s==null?'':s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');}
function msg(t){var e=$('msg');if(t){e.innerHTML=esc(t);e.style.display='block';}else{e.style.display='none';}}
function unlock(){
  if(!AC)return;
  try{if(!ctx){ctx=new AC();}if(ctx.resume){ctx.resume();}}catch(e){ctx=null;}
  $('snd').style.display='none';
}
function chime(){
  if(!ctx)return;
  try{
    var t=ctx.currentTime,f=[880,1320],i,o,g;
    for(i=0;i<2;i++){
      o=ctx.createOscillator();g=ctx.createGain();
      o.frequency.value=f[i];o.connect(g);g.connect(ctx.destination);
      g.gain.setValueAtTime(0.0001,t+i*0.25);
      g.gain.linearRampToValueAtTime(0.4,t+i*0.25+0.02);
      g.gain.linearRampToValueAtTime(0.0001,t+i*0.25+0.4);
      o.start(t+i*0.25);o.stop(t+i*0.25+0.45);
    }
  }catch(e){}
}
function nums(list,isReady,dl){
  var h=[],i,n;
  for(i=0;i<list.length;i++){n=list[i];h.push('<span class="n'+(isReady&&fresh[n]?' new':'')+'">'+n+(dl[n]?'<i>YETKAZISH</i>':'')+'</span>');}
  return h.join('');
}
function poll(){
  if(busy)return;
  busy=true;
  var x=new XMLHttpRequest();
  x.open('GET','/cafe/board/data?k='+encodeURIComponent(K),true);
  x.onreadystatechange=function(){
    if(x.readyState!==4)return;
    busy=false;
    var d=null;
    if(x.status===200){try{d=JSON.parse(x.responseText);}catch(e){d=null;}}
    if(d&&d.ready){
      lastOk=new Date().getTime();msg('');
      var now=lastOk,i,n,any=false,cur={};
      for(i=0;i<d.ready.length;i++){
        n=d.ready[i];cur[n]=1;
        if(seen&&!seen[n]){fresh[n]=now;any=true;}
      }
      for(n in fresh){if(fresh.hasOwnProperty(n)&&(!cur[n]||now-fresh[n]>15000)){delete fresh[n];}}
      seen=cur;
      if(any){chime();}
      if(d.store){$('store').innerHTML=esc(d.store)+' &middot; Buyurtmangiz tayyor';}
      var dl={},dlist=d.delivery||[];
      for(i=0;i<dlist.length;i++){dl[dlist[i]]=1;}
      $('cook').innerHTML=nums(d.cooking,false,dl);
      $('rdy').innerHTML=nums(d.ready,true,dl);
    }else if(x.status===403||x.status===404){
      msg(x.status===403?'Kalit noto\'g\'ri yoki eskirgan: kassadagi yangi manzilni oching':'Tablo moduli o\'chiq (kassada yoqing)');
    }
  };
  try{x.send(null);}catch(e){busy=false;}
}
function tick(){
  var d=new Date(),m=d.getMinutes();
  $('clock').innerHTML=d.getHours()+':'+(m<10?'0':'')+m;
  if(new Date().getTime()-lastOk>10000){msg('Kassa bilan aloqa yo\'q. Wi-Fi ni tekshiring...');}
}
if(AC){$('snd').style.display='block';}
document.onclick=unlock;
document.ontouchstart=unlock;
document.onkeydown=unlock;
poll();tick();
setInterval(poll,2000);
setInterval(tick,1000);
})();
</script>
</body></html>
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::orders::{order_day_of, CafeOrderLine, CafeOrderRecord};

    fn setup(kds: bool, board: bool) -> (Database, String, String) {
        let db = Database::open_in_memory().expect("db");
        let mut f = CafeFeatures::preset("fastfood");
        f.kds = kds;
        f.order_board = board;
        f.save(&db).expect("features");
        let (k, b) = db.cafe_screen_keys().expect("keys");
        (db, k, b)
    }

    fn paid_order(db: &Database, id: &str, no: i64) {
        let now = now_iso();
        let order = CafeOrderRecord {
            id: id.into(),
            sale_id: String::new(),
            order_no: no,
            order_day: order_day_of(&now),
            order_type: "takeaway".into(),
            table_label: String::new(),
            note: String::new(),
            service_charge_uzs: 0,
            kitchen_status: "pending".into(),
            created_at: now,
            lines: vec![CafeOrderLine {
                product_id: "p1".into(),
                name: "Lavash".into(),
                qty: 2,
                note: "achchiq".into(),
                to_kitchen: true,
                kitchen_sent_qty: 0,
                components: Vec::new(),
            }],
            loyalty: None,
            delivery: None,
        };
        db.with_conn(|conn| {
            crate::cafe::prep::on_paid_order_tx(conn, &order, "");
            Ok(())
        })
        .expect("ticket");
    }

    fn get(db: &Database, path: &str, query: &str) -> ScreenResponse {
        route_screen_request("GET", path, query, db)
    }

    fn post(db: &Database, path: &str, query: &str) -> ScreenResponse {
        route_screen_request("POST", path, query, db)
    }

    fn json_of(r: &ScreenResponse) -> serde_json::Value {
        assert_eq!((r.code, r.content_type), (200, CT_JSON), "{}", r.body);
        serde_json::from_str(&r.body).expect("json")
    }

    #[test]
    fn everything_is_404_while_the_modules_are_off() {
        // shop (default)
        let db = Database::open_in_memory().unwrap();
        let (k, b) = db.cafe_screen_keys().unwrap();
        assert_eq!(get(&db, "/cafe/kds", &format!("k={k}")).code, 404);
        assert_eq!(get(&db, "/cafe/board/data", &format!("k={b}")).code, 404);
        // cafe with only the board on: the kitchen screen is 404 (before the key is even looked at)
        let (db, k, b) = setup(false, true);
        let r = get(&db, "/cafe/kds/data", &format!("k={k}"));
        assert_eq!((r.code, r.bad_key), (404, false));
        assert_eq!(post(&db, "/cafe/kds/ready", "k=wrong&t=x").code, 404);
        assert_eq!(get(&db, "/cafe/board", &format!("k={b}")).code, 200);
        // only the kitchen screen on: the board is 404
        let (db, k, b) = setup(true, false);
        assert_eq!(get(&db, "/cafe/board", &format!("k={b}")).code, 404);
        assert_eq!(get(&db, "/cafe/kds", &format!("k={k}")).code, 200);
        assert_eq!(get(&db, "/cafe/kdsx", &format!("k={k}")).code, 404);
        assert_eq!(get(&db, "/cafe/other", &format!("k={k}")).code, 404);
    }

    #[test]
    fn the_key_is_checked_and_each_screen_has_its_own() {
        let (db, k, b) = setup(true, true);
        for q in ["".to_string(), "k=".to_string(), "k=abc".to_string(), format!("k={b}")] {
            let r = get(&db, "/cafe/kds/data", &q);
            assert_eq!((r.code, r.bad_key), (403, true), "query {q}");
        }
        let r = get(&db, "/cafe/board/data", &format!("k={k}"));
        assert_eq!((r.code, r.bad_key), (403, true), "the KDS key does not open the board either");
        assert_eq!(get(&db, "/cafe/board/data", &format!("k={b}")).code, 200);
        // "Yangi kalit": the old URL stops working
        let (k2, _) = db.cafe_screen_keys_regenerate().unwrap();
        assert_eq!(get(&db, "/cafe/kds/data", &format!("k={k}")).code, 403);
        assert_eq!(get(&db, "/cafe/kds/data", &format!("k={k2}")).code, 200);
    }

    #[test]
    fn pages_are_self_contained_html() {
        let (db, k, b) = setup(true, true);
        let kds = get(&db, "/cafe/kds/", &format!("k={k}"));
        assert_eq!((kds.code, kds.content_type), (200, CT_HTML));
        assert!(kds.body.contains("TAYYOR") && kds.body.contains("/cafe/kds/data"));
        let board = get(&db, "/cafe/board", &format!("k={b}"));
        assert_eq!((board.code, board.content_type), (200, CT_HTML));
        assert!(board.body.contains("Tayyorlanmoqda") && board.body.contains("/cafe/board/data"));
        assert!(kds.body.contains("YETKAZISH") && board.body.contains("YETKAZISH"), "delivery badge on both screens");
        for page in [&kds.body, &board.body] {
            assert!(!page.contains("http://") && !page.contains("https://"), "no external files (offline cafe)");
            assert!(!page.contains("=>") && !page.contains("let ") && !page.contains("const "), "ES5 only");
        }
    }

    #[test]
    fn kds_data_and_actions() {
        let (db, k, b) = setup(true, true);
        let empty = json_of(&get(&db, "/cafe/kds/data", &format!("k={k}")));
        assert_eq!(empty, serde_json::json!({"tickets": [], "ready": [], "late_sec": 900}));
        paid_order(&db, "o1", 5);

        let v = json_of(&get(&db, "/cafe/kds/data", &format!("k={k}")));
        let t = &v["tickets"][0];
        assert_eq!(t["heading"], "#5");
        assert_eq!(t["order_no"], 5);
        assert_eq!(t["type_label"], "OLIB KETISH");
        assert_eq!(t["extra"], false);
        assert!(t["age_sec"].is_i64());
        assert_eq!(t["lines"][0], serde_json::json!({"i": 0, "name": "Lavash", "qty": 2, "note": "achchiq", "modifier": false, "struck": false}));
        let id = t["id"].as_str().unwrap().to_string();
        let board = json_of(&get(&db, "/cafe/board/data", &format!("k={b}")));
        assert_eq!((board["cooking"].clone(), board["ready"].clone()), (serde_json::json!([5]), serde_json::json!([])));
        assert_eq!(board["delivery"], serde_json::json!([]), "a takeaway is not marked");
        assert!(board["store"].is_string());

        // GET never changes anything
        assert_eq!(get(&db, "/cafe/kds/ready", &format!("k={k}&t={id}")).code, 405);
        assert_eq!(post(&db, "/cafe/board/data", &format!("k={b}")).code, 405);
        assert_eq!(post(&db, "/cafe/kds/ready", &format!("k={k}")).code, 400, "t required");
        assert_eq!(post(&db, "/cafe/kds/strike", &format!("k={k}&t={id}")).code, 400, "i required");

        assert_eq!(json_of(&post(&db, "/cafe/kds/strike", &format!("k={k}&t={id}&i=0")))["ok"], true);
        assert_eq!(json_of(&get(&db, "/cafe/kds/data", &format!("k={k}")))["tickets"][0]["lines"][0]["struck"], true);
        assert_eq!(json_of(&post(&db, "/cafe/kds/served", &format!("k={k}&t={id}")))["ok"], false, "not ready yet");
        assert_eq!(json_of(&post(&db, "/cafe/kds/ready", &format!("k={k}&t={id}")))["ok"], true);
        let v = json_of(&get(&db, "/cafe/kds/data", &format!("k={k}")));
        assert_eq!(v["tickets"], serde_json::json!([]));
        assert_eq!((v["ready"][0]["id"].as_str(), v["ready"][0]["heading"].as_str()), (Some(id.as_str()), Some("#5")));
        assert_eq!(json_of(&get(&db, "/cafe/board/data", &format!("k={b}")))["ready"], serde_json::json!([5]));
        assert_eq!(json_of(&post(&db, "/cafe/kds/undo", &format!("k={k}&t={id}")))["ok"], true);
        assert_eq!(json_of(&post(&db, "/cafe/kds/ready", &format!("k={k}&t={id}")))["ok"], true);
        assert_eq!(json_of(&post(&db, "/cafe/kds/served", &format!("k={k}&t={id}")))["ok"], true);
        let board = json_of(&get(&db, "/cafe/board/data", &format!("k={b}")));
        assert_eq!((board["cooking"].clone(), board["ready"].clone()), (serde_json::json!([]), serde_json::json!([])));
        assert_eq!(db.cafe_prep_order_status("o1").unwrap(), crate::cafe::prep::PrepStatus::Served);
    }

    /// Real TCP round-trip: the pages need no Bearer token, answer HTML, and a toggled-off module is 404.
    #[test]
    fn served_over_tcp_without_the_phone_token() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (db, k, b) = setup(true, false);
            let port = 38_493u16;
            spawn_embedded_local_server(db, SyncState::new(0), port);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            async fn fetch(port: u16, target: &str) -> String {
                let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!("GET {target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
                s.write_all(req.as_bytes()).await.unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).await.unwrap();
                out
            }
            let page = fetch(port, &format!("/cafe/kds?k={k}")).await;
            assert!(page.starts_with("HTTP/1.1 200"), "{page}");
            assert!(page.contains("Content-Type: text/html") && page.contains("Cache-Control: no-store"));
            let off = fetch(port, &format!("/cafe/board?k={b}")).await;
            assert!(off.starts_with("HTTP/1.1 404"), "{off}");
            let api = fetch(port, "/api/v1/products").await;
            assert!(api.starts_with("HTTP/1.1 401"), "the phone API still needs its token");
        });
    }
}
