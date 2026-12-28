//! "Mijoz ekrani" browser page (see `crate::customer_display`). No phone token: its own secret in the URL
//! (`?k=`, setting `customer_display_key`, shown with a QR in Ombor -> Sozlamalar -> Kassa va printer).
//!
//! Routes:
//! - `GET /display?k=`       the page (plain ES5 HTML, no external files: the shop may have no internet)
//! - `GET /display/data?k=`  [`crate::customer_display::Snapshot`] JSON, polled every 1.5 s
//!
//! Everything is 404 while the setting is off, and a missing / wrong key is ALSO 404 (the page does not even admit
//! it exists); a wrong key counts as a failed auth attempt of that IP (same limiter as the phone API).
#![allow(unused_imports)]
use super::cafe_screens::ScreenResponse;
use super::*;
use crate::customer_display::{DisplayHub, DisplaySettings, HUB};

const CT_JSON: &str = "application/json; charset=utf-8";
const CT_HTML: &str = "text/html; charset=utf-8";
const CT_TEXT: &str = "text/plain; charset=utf-8";

fn resp(code: u16, reason: &'static str, content_type: &'static str, body: String) -> ScreenResponse {
    ScreenResponse { code, reason, content_type, body, bad_key: false }
}

fn not_found() -> ScreenResponse {
    resp(404, "Not Found", CT_TEXT, "Topilmadi".into())
}

/// `true` for the paths this module answers (`/display`, `/display/...`).
pub(crate) fn is_display_path(path: &str) -> bool {
    path == "/display" || path.starts_with("/display/")
}

/// Routes one `/display...` request against `hub` at `now`.
pub(crate) fn route_display_request(
    method: &str,
    path: &str,
    query: &str,
    db: &Database,
    hub: &DisplayHub,
    now: Instant,
) -> ScreenResponse {
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    let Some(rest) = path.strip_prefix("/display") else { return not_found() };
    if !(rest.is_empty() || rest == "/data") {
        return not_found();
    }
    let settings = match DisplaySettings::load(db) {
        Ok(s) => s,
        Err(err) => {
            warn!(error = %err, "Mijoz ekrani sozlamalarini o'qib bo'lmadi");
            return resp(500, "Internal Server Error", CT_JSON, r#"{"error":"internal"}"#.into());
        }
    };
    if !settings.enabled {
        return not_found();
    }
    let q = parse_query_params(query);
    let given = q.get("k").map(|s| s.trim()).unwrap_or("");
    if given.is_empty() || settings.key.is_empty() || !constant_time_eq(given.as_bytes(), settings.key.as_bytes()) {
        let mut r = not_found();
        r.bad_key = true;
        return r;
    }
    if !method.eq_ignore_ascii_case("GET") {
        return resp(405, "Method Not Allowed", CT_TEXT, "Method not allowed".into());
    }
    if rest.is_empty() {
        return resp(200, "OK", CT_HTML, DISPLAY_HTML.to_string());
    }
    match serde_json::to_string(&hub.snapshot(&settings, now)) {
        Ok(s) => resp(200, "OK", CT_JSON, s),
        Err(err) => {
            warn!(error = %err, "Mijoz ekrani javobini yozib bo'lmadi");
            resp(500, "Internal Server Error", CT_JSON, r#"{"error":"internal"}"#.into())
        }
    }
}

/// Serves a `/display...` request (called by the connection handler before the Bearer check).
pub(crate) async fn serve_display_request(
    stream: &mut TcpStream,
    peer_ip: IpAddr,
    method: &str,
    path: &str,
    query: &str,
    db: &Database,
) -> std::io::Result<()> {
    let r = if auth_is_blocked(peer_ip) {
        resp(429, "Too Many Requests", CT_TEXT, "Juda ko'p noto'g'ri urinish. 1 daqiqa kuting.".into())
    } else {
        let (m, p, q, d) = (method.to_string(), path.to_string(), query.to_string(), db.clone());
        // A settings read (SQLite) per poll: on the blocking pool, never on an async worker.
        match tokio::task::spawn_blocking(move || route_display_request(&m, &p, &q, &d, &HUB, Instant::now())).await {
            Ok(r) => r,
            Err(err) => {
                warn!(error = %err, "Mijoz ekrani so'rovida xato");
                resp(500, "Internal Server Error", CT_JSON, r#"{"error":"internal"}"#.into())
            }
        }
    };
    if r.bad_key {
        auth_record_failure(peer_ip);
    }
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

/// The customer display page. Plain ES5 (old Android tablets / TV browsers), no external files.
/// Landscape: receipt left, JAMI right. Portrait: receipt on top, JAMI below. Dark (default) or white background.
pub(crate) const DISPLAY_HTML: &str = r##"<!DOCTYPE html>
<html lang="uz"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,user-scalable=no">
<title>Mijoz ekrani</title>
<style>
html,body{margin:0;padding:0;height:100%;overflow:hidden;font-family:Arial,Helvetica,sans-serif}
body{background:#09090B;color:#FFFFFF}
body.light{background:#F4F6F9;color:#131B26}
.v{display:none}
#top{position:absolute;left:0;right:0;top:0;height:64px;line-height:64px;padding:0 24px;background:#000;color:#fff;font-size:28px;font-weight:bold;white-space:nowrap;overflow:hidden}
body.light #top{background:#131B26}
#top .r{float:right;font-size:24px;color:#A1A1AA}
#main{position:absolute;left:0;right:0;top:64px;bottom:0}
#list{position:absolute;left:0;top:0;bottom:0;width:60%;overflow:hidden;padding:8px 0}
#side{position:absolute;right:0;top:0;bottom:0;width:40%;background:#121215;border-left:4px solid #10B981;padding:20px 24px;box-sizing:border-box}
body.light #side{background:#FFFFFF}
.row{padding:10px 24px;border-bottom:1px solid #27272A;font-size:24px;font-size:2.6vw}
body.light .row{border-bottom-color:#D8DEE6}
.row .n{font-weight:bold;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.row .d{color:#A1A1AA;font-size:20px;font-size:2vw;margin-top:2px}
body.light .row .d{color:#5B6676}
.row .t{float:right;font-weight:bold;margin-left:16px}
.row.last{background:#052E22}
body.light .row.last{background:#D1FAE5}
.more{padding:6px 24px;color:#A1A1AA;font-size:18px}
.x{font-size:24px;font-size:2.4vw;padding:6px 0;overflow:hidden}
.x b{float:right}
.x.minus b{color:#34D399}
body.light .x.minus b{color:#047857}
#jl{margin-top:18px;font-size:30px;font-size:3vw;font-weight:bold;color:#10B981;letter-spacing:2px}
#jt{font-size:72px;font-size:8vw;font-weight:bold;line-height:1.05;word-wrap:break-word}
#jt span{font-size:28px;font-size:2.6vw}
.center{position:absolute;left:0;right:0;top:0;bottom:0;text-align:center;padding:0 24px}
.big{font-size:64px;font-size:9vmin;font-weight:bold}
.mid{font-size:32px;font-size:4.5vmin;color:#A1A1AA;margin-top:16px}
body.light .mid{color:#5B6676}
#idle .inner,#paid .inner{position:absolute;left:0;right:0;top:30%}
#promo{margin-top:28px;font-size:36px;font-size:5vmin;color:#10B981;font-weight:bold}
#thanks{color:#10B981}
#chg{margin-top:28px;font-size:40px;font-size:6vmin}
#chg b{display:block;font-size:80px;font-size:13vmin;color:#FBBF24}
body.light #chg b{color:#B45309}
#msg{display:none;position:absolute;left:0;right:0;bottom:0;background:#EF4444;color:#fff;font-size:20px;padding:10px 24px;font-weight:bold}
@media (orientation: portrait){
#list{width:auto;right:0;bottom:42%}
#side{width:auto;left:0;top:58%;border-left:0;border-top:4px solid #10B981}
.row{font-size:4vw}.row .d{font-size:3.2vw}.x{font-size:3.6vw}#jl{font-size:4.4vw}#jt{font-size:12vw}#jt span{font-size:4vw}
}
</style></head>
<body>
<div id="top"><span class="r" id="clock"></span><span id="store">Xush kelibsiz</span></div>
<div id="main">
 <div id="idle" class="center v"><div class="inner"><div class="big" id="istore"></div><div class="mid">Xush kelibsiz!</div><div id="promo"></div></div></div>
 <div id="cart" class="v"><div id="list"></div><div id="side"><div id="xs"></div><div id="jl">JAMI</div><div id="jt"></div></div></div>
 <div id="paid" class="center v"><div class="inner"><div class="big" id="thanks">Rahmat!</div><div class="mid">Xaridingiz uchun rahmat</div><div id="chg"></div></div></div>
</div>
<div id="msg"></div>
<script>
(function(){
var K=(function(){var m=/[?&]k=([^&#]+)/.exec(location.search);return m?decodeURIComponent(m[1]):'';})();
var last='',lastOk=new Date().getTime(),busy=false;
function $(id){return document.getElementById(id);}
function esc(s){return String(s==null?'':s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');}
function msg(t){var e=$('msg');if(t){e.innerHTML=esc(t);e.style.display='block';}else{e.style.display='none';}}
function show(id){var a=['idle','cart','paid'],i;for(i=0;i<a.length;i++){$(a[i]).style.display=(a[i]===id?'block':'none');}}
function xrow(label,v,minus){return v?'<div class="x'+(minus?' minus':'')+'"><b>'+(minus?'- ':'')+esc(v)+'</b>'+esc(label)+'</div>':'';}
function render(d){
  document.body.className=d.dark?'':'light';
  $('store').innerHTML=esc(d.store);
  if(d.mode==='paid'&&d.paid){
    var p=d.paid;
    $('chg').innerHTML=p.change?'Qaytim<b>'+esc(p.change)+' so\'m</b>':'To\'landi<b>'+esc(p.total)+' so\'m</b>';
    show('paid');return;
  }
  if(d.mode==='cart'){
    var h=[],i,l,n=d.lines.length;
    if(d.hidden){h.push('<div class="more">... yana '+d.hidden+' ta qator</div>');}
    for(i=0;i<n;i++){
      l=d.lines[i];
      h.push('<div class="row'+(i===n-1?' last':'')+'"><span class="t">'+esc(l.total)+'</span><div class="n">'+esc(l.name)+'</div><div class="d">'+esc(l.qty)+' &times; '+esc(l.price)+'</div></div>');
    }
    $('list').innerHTML=h.join('');
    $('list').scrollTop=$('list').scrollHeight;
    $('xs').innerHTML=xrow('Tovarlar ('+d.count+')',d.subtotal,false)+xrow('Chegirma',d.discount,true)+xrow('Bonus',d.bonus,true)+xrow('Xizmat haqi',d.service,false)+xrow('Yetkazish',d.delivery,false);
    $('jt').innerHTML=esc(d.total)+' <span>so\'m</span>';
    show('cart');return;
  }
  $('istore').innerHTML=esc(d.store);
  $('promo').innerHTML=esc(d.promo);
  show('idle');
}
function poll(){
  if(busy)return;
  busy=true;
  var x=new XMLHttpRequest();
  x.open('GET','/display/data?k='+encodeURIComponent(K)+'&t='+new Date().getTime(),true);
  x.onreadystatechange=function(){
    if(x.readyState!==4)return;
    busy=false;
    if(x.status===200){
      lastOk=new Date().getTime();msg('');
      if(x.responseText!==last){
        var d=null;
        try{d=JSON.parse(x.responseText);}catch(e){d=null;}
        if(d&&d.mode){last=x.responseText;render(d);}
      }
    }else if(x.status===404){
      msg('Mijoz ekrani o\'chiq yoki kalit eskirgan: kassadagi yangi manzilni oching');
    }
  };
  try{x.send(null);}catch(e){busy=false;}
}
function tick(){
  var d=new Date(),m=d.getMinutes();
  $('clock').innerHTML=d.getHours()+':'+(m<10?'0':'')+m;
  if(new Date().getTime()-lastOk>10000){msg('Kassa bilan aloqa yo\'q. Wi-Fi ni tekshiring...');}
}
show('idle');
poll();tick();
setInterval(poll,1500);
setInterval(tick,1000);
})();
</script>
</body></html>
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::customer_display::{self as cd, CartView, PaidView};

    fn setup(enabled: bool) -> (Database, String) {
        let db = Database::open_in_memory().expect("db");
        let key = cd::display_key(&db).expect("key");
        cd::set_enabled_in_db(&db, enabled).expect("enabled");
        (db, key)
    }

    fn get(db: &Database, hub: &DisplayHub, path: &str, query: &str) -> ScreenResponse {
        route_display_request("GET", path, query, db, hub, Instant::now())
    }

    #[test]
    fn off_by_default_everything_is_404() {
        let db = Database::open_in_memory().expect("db");
        let hub = DisplayHub::new();
        let r = get(&db, &hub, "/display/data", "k=");
        assert_eq!((r.code, r.bad_key), (404, false));
        let (db, key) = setup(false);
        let r = get(&db, &hub, "/display", &format!("k={key}"));
        assert_eq!((r.code, r.bad_key), (404, false), "off: 404 before the key is looked at");
    }

    #[test]
    fn wrong_or_missing_key_is_404_and_counts_as_a_failed_attempt() {
        let (db, key) = setup(true);
        let hub = DisplayHub::new();
        for q in ["".to_string(), "k=".to_string(), "k=abc".to_string(), format!("k={key}x")] {
            for p in ["/display", "/display/data"] {
                let r = get(&db, &hub, p, &q);
                assert_eq!((r.code, r.bad_key), (404, true), "{p}?{q}");
                assert!(!r.body.contains("cart") && !r.body.contains("JAMI"));
            }
        }
        // "Yangi kalit": the old URL stops working
        let k2 = cd::regenerate_key(&db).expect("regen");
        assert_eq!(get(&db, &hub, "/display/data", &format!("k={key}")).code, 404);
        assert_eq!(get(&db, &hub, "/display/data", &format!("k={k2}")).code, 200);
        // the KDS / board keys never open it
        let (kds, board) = db.cafe_screen_keys().expect("cafe keys");
        assert_eq!(get(&db, &hub, "/display/data", &format!("k={kds}")).code, 404);
        assert_eq!(get(&db, &hub, "/display/data", &format!("k={board}")).code, 404);
    }

    #[test]
    fn page_and_data_with_the_right_key() {
        let (db, key) = setup(true);
        db.set_setting("store_name", "Baraka").expect("store");
        cd::save_promo(&db, "Bugun Pepsi -10%").expect("promo");
        let hub = DisplayHub::new();
        hub.set_enabled(true);

        let page = get(&db, &hub, "/display/", &format!("k={key}"));
        assert_eq!((page.code, page.content_type), (200, CT_HTML));
        assert!(page.body.contains("/display/data") && page.body.contains("Rahmat!") && page.body.contains("Qaytim"));
        assert!(!page.body.contains("http://") && !page.body.contains("https://"), "no external files");
        assert!(!page.body.contains("=>") && !page.body.contains("let ") && !page.body.contains("const "), "ES5 only");

        let idle: serde_json::Value = serde_json::from_str(&get(&db, &hub, "/display/data", &format!("k={key}")).body).expect("json");
        assert_eq!((idle["mode"].as_str(), idle["store"].as_str(), idle["promo"].as_str()), (Some("idle"), Some("Baraka"), Some("Bugun Pepsi -10%")));
        assert_eq!(idle["dark"], true);

        let view = CartView {
            lines: vec![cd::DisplayLine { name: "Pepsi 1L".into(), qty: "2".into(), price: "12 000".into(), total: "24 000".into() }],
            subtotal: 24_000,
            total: 24_000,
            ..CartView::empty()
        };
        hub.publish_cart(view, 3);
        let r = get(&db, &hub, "/display/data", &format!("k={key}"));
        assert_eq!((r.code, r.content_type), (200, CT_JSON));
        let v: serde_json::Value = serde_json::from_str(&r.body).expect("json");
        assert_eq!(v["mode"], "cart");
        assert_eq!(v["lines"][0], serde_json::json!({"name": "Pepsi 1L", "qty": "2", "price": "12 000", "total": "24 000"}));
        assert_eq!(v["total"], "24 000");

        hub.publish_paid(PaidView { total: 24_000, paid: 30_000, change: 6_000, method: "Naqd".into() }, 3, Instant::now());
        let v: serde_json::Value = serde_json::from_str(&get(&db, &hub, "/display/data", &format!("k={key}")).body).expect("json");
        assert_eq!((v["mode"].as_str(), v["paid"]["change"].as_str()), (Some("paid"), Some("6 000")));

        assert_eq!(route_display_request("POST", "/display/data", &format!("k={key}"), &db, &hub, Instant::now()).code, 405);
        assert_eq!(get(&db, &hub, "/display/other", &format!("k={key}")).code, 404);
        assert_eq!(get(&db, &hub, "/displayx", &format!("k={key}")).code, 404);
    }

    #[test]
    fn display_paths() {
        assert!(is_display_path("/display") && is_display_path("/display/") && is_display_path("/display/data"));
        assert!(!is_display_path("/displayx") && !is_display_path("/cafe/kds") && !is_display_path("/"));
    }

    /// Real TCP round-trip through the connection handler: no Bearer token, 404 with a wrong key.
    #[test]
    fn served_over_tcp_with_its_own_key() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            let (db, key) = setup(true);
            let port = 38_517u16;
            spawn_embedded_local_server(db, SyncState::new(0), port);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            async fn fetch(port: u16, target: &str) -> String {
                let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
                let req = format!("GET {target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
                s.write_all(req.as_bytes()).await.expect("write");
                let mut out = String::new();
                s.read_to_string(&mut out).await.expect("read");
                out
            }
            let page = fetch(port, &format!("/display?k={key}")).await;
            assert!(page.starts_with("HTTP/1.1 200"), "{page}");
            assert!(page.contains("Content-Type: text/html") && page.contains("Cache-Control: no-store"));
            let data = fetch(port, &format!("/display/data?k={key}")).await;
            assert!(data.starts_with("HTTP/1.1 200") && data.contains("\"mode\""), "{data}");
            let bad = fetch(port, "/display/data?k=nope").await;
            assert!(bad.starts_with("HTTP/1.1 404"), "{bad}");
        });
    }
}
