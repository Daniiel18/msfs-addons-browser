//! (v6.2.53) flightsim.to livery download using the user's account.
//!
//! Two paths coexist:
//!   · `open_livery_browser` — EMBEDDED browser (WebviewWindow) to flightsim.to
//!     with download capture. It came up blank; in v6.2.53 we try the fix of
//!     disabling the drag&drop handler (a known cause of a blank page in
//!     WebView2 with multi-webview) + Chrome UA + navigation logging.
//!   · `start_livery_download_watch` — reliable FALLBACK: opens flightsim.to in the
//!     real browser and watches the Downloads folder to auto-install.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::download::manager::HosterStatus;

const LIVERY_WIN: &str = "livery-browser";

/// (24/10) The liveries window was closed with a download in progress: it is
/// hidden, downloading, and really closes when the last download finishes.
static LIVERY_CLOSING: AtomicBool = AtomicBool::new(false);

/// (v7) PARENT folder of extensions for the WebView (contains `ublock-lite/`).
/// Prepared by `lib.rs` at startup (extracts the bundled zip of uBlock Origin
/// Lite). The download windows use it to load the extension and kill
/// the hosters' ads (mixdrop, etc.). None → not loaded/extracted.
static UBOL_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Called once from `lib.rs` after extracting the extension.
pub(crate) fn set_extensions_dir(dir: PathBuf) {
    let _ = UBOL_DIR.set(dir);
}

/// (v7) Temporary folder where the HOSTER browser's downloads land
/// (modsfire, mixdrop, sceneryaddons' get.php…). The frontend recognizes it
/// (`isEmbeddedDownload`) to auto-install + auto-delete without asking.
const MIRROR_DL_DIR: &str = "simfleet-mirror-dl";

/// Chrome User-Agent for the HTTP client (`reqwest`) that downloads/resumes the
/// final file — some CDNs reject reqwest's default UA.
///
/// (v7.4.2) It is NO longer applied to the WebView windows: the fixed UA said
/// "Chrome/131" while the real engine (WebView2, now 155) sends its Client
/// Hints with its true version and brand. Anti-bot checks
/// (Cloudflare Turnstile on mixdrop & co.) see two identities that don't match
/// and ALWAYS reject the challenge, no matter how much the user solves it
/// ("verify you are human" in a loop). Without the override, UA and Client Hints
/// match (= a normal Edge) and the user can solve the challenge normally.
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// (v7) Driver of the flightsim.to page (speeds up the download
/// countdown). (19/10) At module level: shared by the liveries window and
/// the flightsim.to embedded in Explore (`flightsim_embed`).
const LIVERY_DRIVER_JS: &str = r#"
(function(){
  try { window.__simfleetLivery = true; } catch(e){}
  function fastCountdown(){
    try {
      var _sto = window.setTimeout, _sti = window.setInterval;
      function clamp(d){ return (typeof d === 'number' && d >= 500 && d <= 2000) ? 40 : d; }
      window.setTimeout = function(fn, d){
        var a = Array.prototype.slice.call(arguments, 2);
        return _sto.apply(window, [fn, clamp(d)].concat(a));
      };
      window.setInterval = function(fn, d){
        var a = Array.prototype.slice.call(arguments, 2);
        return _sti.apply(window, [fn, clamp(d)].concat(a));
      };
    } catch(e){}
  }
  try {
    if (document.readyState === 'complete') { setTimeout(fastCountdown, 2000); }
    else { window.addEventListener('load', function(){ setTimeout(fastCountdown, 2000); }); }
  } catch(e){}
  // (v7 fix) The overlay is NOT triggered by the countdown text (that covered
  // and blocked the Download button that appears AFTERWARDS). The overlay
  // appears when the download really STARTS (on_download Requested → eval), as
  // on the hosters, and goes away when it ends (on_download Finished → eval).
})();
"#;

/// Embedded flightsim.to browser with download capture.
#[tauri::command]
pub async fn open_livery_browser(
    app: tauri::AppHandle,
    url: Option<String>,
) -> Result<(), String> {
    let start = url.unwrap_or_else(|| "https://flightsim.to/liveries".to_string());
    tracing::info!(target: "livery", "open_livery_browser START → {}", start);
    let parsed: tauri::Url = start.parse().map_err(|e| crate::tr!("livery.invalidUrl", e = e))?;

    // (v6.2.57.2) Already open → NAVIGATE to the new URL + show + focus. Now
    // the command is `async`, so `navigate()` no longer hangs the UI thread (that was the
    // deadlock we fixed). That way a 2nd GSX badge does the real search for the
    // new ICAO in the same window, not just focus.
    if let Some(w) = app.get_webview_window(LIVERY_WIN) {
        tracing::info!(target: "livery", "reopen: navigate → {}", start);
        // If it was hidden finishing a download, it becomes the normal window again.
        LIVERY_CLOSING.store(false, Ordering::SeqCst);
        let _ = w.navigate(parsed);
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }

    let dl_dir = std::env::temp_dir().join("simfleet-livery-dl");
    let _ = std::fs::create_dir_all(&dl_dir);

    let app_emit = app.clone();
    let dl_dir_cb = dl_dir.clone();

    // (v6.2.60) Last flightsim.to file page (`/file/<id>` or
    // `/addon/<id>`) visited in the embedded one. Written by `on_navigation` and
    // read by `on_download` to associate the download with its `file_id` → tracking of
    // addon updates once installed.
    let last_file_page: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let lfp_nav = last_file_page.clone();
    let lfp_dl = last_file_page.clone();
    // (v8.3) Downloads → jobs of the Downloads panel.
    let url_jobs: ExternalJobs = Arc::new(Mutex::new(HashMap::new()));
    let url_jobs_dl = url_jobs.clone();
    // For the overlay's ✕ button (close the liveries window).
    let app_cancel_lv = app.clone();
    let app_close_lv = app.clone();
    let url_jobs_done = url_jobs.clone();
    LIVERY_CLOSING.store(false, Ordering::SeqCst);

    // (v6.2.55) FIX for the BLANK render: providing an `initialization_script`
    // forces Tauri to prepare the injection pipeline BEFORE navigating.
    // (v6.2.66) Ads are blocked at the NETWORK level (`install_web_guards`),
    // NOT via CSS/JS (that froze/blackened the page).
    //
    // (v7, 6.2.82) SKIP of the flightsim.to download countdown
    // ("your download will start in N seconds"), done RIGHT:
    //   · BEFORE (broken): a MutationObserver blindly clicked any download link
    //     on seeing the text → sometimes it downloaded an intermediate 'd.php' page
    //     (invalid zip: "Could not find EOCD"). Removed.
    //   · NOW: we trim the timers in the countdown range (500–2000 ms →
    //     40 ms) so the counter runs on its own and flightsim.to fires the
    //     REAL CDN download (which we capture properly). The override is installed
    //     AFTER `load` (+2 s) so as NOT to break hydration/clicks (hard
    //     rule: overriding timers at document-start leaves the page not accepting
    //     clicks until F5). It only affects NEW timers (the countdown starts
    //     on pressing Download, with the override already in place).
    // (v7) Overlay: on flightsim.to the user NAVIGATES to search, so the
    // blocking overlay does NOT go from startup — it appears ONLY when
    // the download starts (the counter text appears), blocks ~5 s (covers the
    // accelerated countdown) and turns itself off so browsing can continue.

    // Shared overlay + liveries driver, with the app's language.
    let lang = pref_language(&app).await;
    let livery_init = flightsim_init_script(&lang);

    let mut builder = WebviewWindowBuilder::new(&app, LIVERY_WIN, WebviewUrl::External(parsed))
        .initialization_script(livery_init.as_str())
        .title(crate::tr!("livery.windowTitle"))
        // (v7.1) FLOATING window smaller than the main one. It is OWNED by the
        // `main` window (set below, before `build`) → it stays ALWAYS
        // on top of SimFleet but NOT on top of the rest of the Windows apps, so the
        // user can keep using their PC while the download runs. (Before it
        // was `always_on_top` = it went over EVERYTHING and blocked the monitor.)
        .inner_size(1024.0, 720.0)
        .min_inner_size(820.0, 560.0)
        .center()
        .focused(true)
        // (v7.4.2) No `.user_agent(CHROME_UA)`: see the note on `CHROME_UA`.
        // (v6.2.53) BLANK HYPOTHESIS: the drag&drop handler that Tauri installs
        // on each webview breaks WebView2's rendering on some sites. We
        // disable it on THIS window (we don't need to drop files here).
        .disable_drag_drop_handler()
        .on_navigation(move |url| {
            let us = url.as_str();
            // (v7) Sentinel of the overlay's ✕ button → close the window.
            if us.contains("cancel.simfleet.invalid") {
                if let Some(w) = app_cancel_lv.get_webview_window(LIVERY_WIN) {
                    let _ = w.close();
                }
                return false;
            }
            tracing::info!(target: "livery", "webview navigates → {}", us);
            // (v6.2.60) Remember the last flightsim.to file page
            // to associate the next download with its file_id.
            if crate::flightsim_track::file_id_from_url(us).is_some() {
                if let Ok(mut g) = lfp_nav.lock() {
                    *g = Some(us.to_string());
                }
            }
            true
        })
        .on_page_load(|_w, payload| {
            tracing::info!(
                target: "livery",
                "webview page_load {:?} → {}",
                payload.event(), payload.url()
            );
        })
        .on_download(move |webview, event| {
            let finished = matches!(event, tauri::webview::DownloadEvent::Finished { .. });
            // (19/10) Logic shared with the flightsim.to embedded in Explore.
            let keep = handle_flightsim_download(&app_emit, &dl_dir_cb, &lfp_dl, &url_jobs_dl, &webview, event);
            // (24/10) It had been closed with the download in progress: once the
            // last one finishes, it really closes (outside this WebView2 callback).
            if finished && LIVERY_CLOSING.load(Ordering::SeqCst) && url_jobs_done.lock().unwrap().is_empty() {
                LIVERY_CLOSING.store(false, Ordering::SeqCst);
                let app = app_close_lv.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(w) = app.get_webview_window(LIVERY_WIN) {
                        tracing::info!(target: "livery", "downloads finished: closing the liveries window");
                        let _ = w.destroy();
                    }
                });
            }
            keep
        });
    // (v7) uBlock Origin Lite also in the flightsim.to window (same
    // extension; if it didn't load, it is ignored).
    if let Some(dir) = UBOL_DIR.get() {
        builder = builder.browser_extensions_enabled(true).extensions_path(dir);
    }
    // (v7.1) OWNED by the main window → on top of SimFleet but NOT on top
    // of the rest of the Windows apps (the user can use their PC while it downloads).
    if let Some(main_win) = app.get_webview_window("main") {
        builder = builder.parent(&main_win).map_err(|e| e.to_string())?;
    }
    let win = builder.build().map_err(|e| e.to_string())?;

    // (24/10) Closing the window with a download in progress left it paused
    // forever: the download belongs to THIS window's WebView2. Now it is hidden
    // and keeps downloading (with its progress in Downloads); it closes itself when done.
    {
        let jobs = url_jobs.clone();
        let w = win.clone();
        win.on_window_event(move |e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                if !jobs.lock().unwrap().is_empty() {
                    api.prevent_close();
                    LIVERY_CLOSING.store(true, Ordering::SeqCst);
                    let _ = w.hide();
                    tracing::info!(target: "livery", "liveries window hidden: the download continues in Downloads");
                }
            }
        });
    }

    // (v6.2.66) Ad blocker AT THE NETWORK LEVEL: blocks requests to
    // ad/tracking domains (doesn't hide them with CSS/JS). Doesn't touch the DOM or
    // the SPA's hydration — no more freezes or black screens.
    // (v7) Liveries without popup blocking (the usual behavior).
    #[cfg(target_os = "windows")]
    {
        install_web_guards(win.as_ref(), false);
        install_download_progress(win.as_ref());
        install_external_job_progress(win.as_ref(), app.clone(), url_jobs.clone());
    }

    tracing::info!(target: "livery", "embedded livery browser opened → {}", start);
    Ok(())
}

/// (v7) SimFleet overlay injected into the WebView. It is ADDITIVE DOM (a `<div>`
/// + keyboard listener), it does NOT override native globals → it doesn't trigger the hosters'
/// anti-tamper. Exposes `window.__sfSet(mode, msg)`:
///   · `'block'` → covers the whole screen, blocks clicks ("downloading" spinner),
///     and blocks F5/Ctrl+R. PROGRAMMATIC clicks (auto-advance) still go through.
///   · `'hint'`  → NON-blocking banner at the top (e.g. "solve the captcha").
///   · `'off'`   → hidden.
const OVERLAY_JS: &str = r#"
(function(){
  if(window.__sfOv) return;
  // Language: Rust sets `window.__sfLang` ('es'|'en'|''); '' → navigator.language.
  var en=(window.__sfLang==='en')||(!window.__sfLang&&(navigator.language||'').toLowerCase().indexOf('es')!==0);
  window.__sfL = en ? {
    dl:'SimFleet is downloading…',
    sub:"Don't touch anything — it's automatic and installs when it's done.",
    proc:'Processing files…',
    procsub:"Almost there — SimFleet is extracting and will open the install window.",
    cap:'🔒  Solve the captcha to continue',
    click:'👉  Click DOWNLOAD to get the file — SimFleet installs it automatically',
    clickvd:'👉  Click Download — SimFleet takes care of the rest',
    prep:'The download is about to start…',
    prepsub:"The server is preparing the file. In a few seconds this window gets out of the way and the progress continues in Downloads.",
    nostart:"⚠️  The download didn't start — click Download again (or Cancel and retry from SimFleet)",
    cancel:'Cancel'
  } : {
    dl:'SimFleet está descargando…',
    sub:'No toques nada — se hace solo y se instala al terminar.',
    proc:'Procesando archivos…',
    procsub:'Casi listo — SimFleet está extrayendo y abrirá la ventana de instalación.',
    cap:'🔒  Resolvé el captcha para continuar',
    click:'👉  Hacé clic en DESCARGAR para bajar el archivo — se instala solo',
    clickvd:'👉  Hacé clic en Download — SimFleet se encarga del resto',
    prep:'La descarga está por empezar…',
    prepsub:'El servidor está preparando el archivo. En unos segundos esta ventana se quita sola y el progreso sigue en Descargas.',
    nostart:'⚠️  La descarga no arrancó — volvé a pulsar Download (o Cancelar y reintentá desde SimFleet)',
    cancel:'Cancelar'
  };
  var S={mode:'off',msg:''}; window.__sfOv=S;
  function el(i){return document.getElementById(i);}
  function scrollLock(on){
    try{
      var de=document.documentElement, bd=document.body;
      if(de) de.style.overflow=on?'hidden':'';
      if(bd) bd.style.overflow=on?'hidden':'';
    }catch(e){}
  }
  function build(){
    if(el('__sfov')) return el('__sfov');
    var st=document.createElement('style');
    st.textContent='@keyframes sfbar{0%{transform:translateX(-130%)}100%{transform:translateX(340%)}}'
      +'#__sfov_cancel:hover{background:#dc2626 !important}';
    (document.head||document.documentElement).appendChild(st);
    var o=document.createElement('div'); o.id='__sfov';
    o.style.cssText='position:fixed;left:0;top:0;right:0;bottom:0;z-index:2147483646;'
      +'display:none;flex-direction:column;align-items:center;justify-content:center;'
      +'gap:22px;font-family:system-ui,Segoe UI,Roboto,sans-serif;color:#eafaf1';
    // Download block: title + subtitle + (bar with % · speed on the left / ETA on the right).
    var main=document.createElement('div'); main.id='__sfov_main';
    main.style.cssText='display:none;flex-direction:column;align-items:center;gap:14px';
    var m=document.createElement('div'); m.id='__sfov_m';
    m.style.cssText='font-size:18px;font-weight:700;text-align:center;max-width:82vw';
    var s=document.createElement('div'); s.id='__sfov_s';
    s.style.cssText='font-size:13px;color:#93c5a9;text-align:center;max-width:82vw';
    var wrap=document.createElement('div');
    wrap.style.cssText='display:flex;flex-direction:column;gap:7px;width:360px;max-width:80vw';
    var bar=document.createElement('div');
    bar.style.cssText='width:100%;height:9px;border-radius:999px;background:rgba(34,197,94,.16);overflow:hidden';
    var fill=document.createElement('div'); fill.id='__sfov_fill';
    fill.style.cssText='width:38%;height:100%;border-radius:999px;'
      +'background:linear-gradient(90deg,#16a34a,#4ade80);animation:sfbar 1.1s ease-in-out infinite';
    bar.appendChild(fill);
    var row=document.createElement('div');
    row.style.cssText='display:flex;justify-content:space-between;align-items:baseline;width:100%;font-size:12.5px';
    var pct=document.createElement('div'); pct.id='__sfov_pct'; pct.style.cssText='color:#eafaf1;font-weight:600';
    var eta=document.createElement('div'); eta.id='__sfov_eta'; eta.style.cssText='color:#93c5a9';
    row.appendChild(pct); row.appendChild(eta);
    wrap.appendChild(bar); wrap.appendChild(row);
    main.appendChild(m); main.appendChild(s); main.appendChild(wrap);
    // Hint banner (captcha / mixdrop) — fixed at the top, non-blocking.
    var hint=document.createElement('div'); hint.id='__sfov_hint';
    hint.style.cssText='position:fixed;top:14px;left:50%;transform:translateX(-50%);'
      +'font-size:15px;font-weight:700;background:rgba(6,10,16,.94);padding:10px 16px;'
      +'border-radius:12px;border:1px solid rgba(34,197,94,.45);border-left:4px solid #22c55e;'
      +'max-width:84vw;text-align:center;display:none;pointer-events:none';
    // Cancel button (RED). While downloading it sits under the labels; in the
    // other phases it is fixed at the bottom centre (always available — it
    // replaces the window's close button, which was removed).
    var cancel=document.createElement('div'); cancel.id='__sfov_cancel';
    cancel.style.cssText='pointer-events:auto;cursor:pointer;user-select:none;'
      +'background:#b91c1c;color:#fff;font-weight:700;font-size:13px;padding:9px 30px;'
      +'border-radius:10px;border:1px solid rgba(255,255,255,.12);box-shadow:0 6px 18px rgba(0,0,0,.4)';
    cancel.textContent=window.__sfL.cancel;
    cancel.onclick=function(){ try{ location.href='https://cancel.simfleet.invalid/'; }catch(e){} };
    o.appendChild(main); o.appendChild(hint); o.appendChild(cancel);
    (document.body||document.documentElement).appendChild(o);
    return o;
  }
  function render(){
    var o=build(),main=el('__sfov_main'),hint=el('__sfov_hint'),cancel=el('__sfov_cancel');
    o.style.display='flex';
    if(S.mode==='block'||S.mode==='prep'){
      o.style.background='rgba(6,10,16,.94)'; o.style.pointerEvents='auto'; o.style.justifyContent='center';
      main.style.display='flex'; hint.style.display='none';
      cancel.style.position='static'; cancel.style.transform='';
      if(S.mode==='prep'){
        // (v8.3) Clicked, but the server isn't sending the file yet (VaultDrop
        // takes 5–15 s): indeterminate bar and a note that it is about to start.
        el('__sfov_m').textContent=window.__sfL.prep;
        el('__sfov_s').textContent=window.__sfL.prepsub;
        var pf=el('__sfov_fill'); if(pf){ pf.style.transition='none'; pf.style.width='38%'; pf.style.animation='sfbar 1.1s ease-in-out infinite'; }
        var pp=el('__sfov_pct'); if(pp) pp.textContent='';
        var pe=el('__sfov_eta'); if(pe) pe.textContent='';
      } else if(window.__sfProc){
        el('__sfov_m').textContent=window.__sfL.proc;
        el('__sfov_s').textContent=window.__sfL.procsub;
      } else {
        el('__sfov_m').textContent=window.__sfL.dl+(window.__sfPart?('  ·  '+window.__sfPart):'');
        el('__sfov_s').textContent=window.__sfL.sub;
      }
      scrollLock(true);
    } else {
      // off / hint: the page stays interactive; only Cancel (bottom centre)
      // and, in hint, the banner at the top.
      o.style.background='transparent'; o.style.pointerEvents='none'; o.style.justifyContent='center';
      main.style.display='none';
      if(S.mode==='hint'){ hint.style.display='block'; hint.textContent=S.msg||window.__sfL.cap; }
      else { hint.style.display='none'; }
      cancel.style.position='fixed'; cancel.style.left='50%'; cancel.style.bottom='16px';
      cancel.style.transform='translateX(-50%)';
      scrollLock(false);
    }
  }
  window.__sfSet=function(mode,msg){
    // (fix) If nothing changed, do NOT re-render: the driver calls __sfSet every
    // 400 ms while downloading, and re-rendering would overwrite the progress %.
    if(S.mode===mode && S.msg===(msg||'')) return;
    S.mode=mode; S.msg=msg||''; try{render();}catch(e){}
  };
  // (v7) REAL progress (pushed by Rust through ExecuteScript from BytesReceivedChanged):
  // determinate bar + "% · speed" on the LEFT and "ETA" on the RIGHT.
  window.__sfProgress=function(pct,speed,eta){
    try{
      var f=el('__sfov_fill'), pctEl=el('__sfov_pct'), etaEl=el('__sfov_eta');
      if(pct>=0){
        var p=Math.max(2,Math.min(100,pct));
        if(f){ f.style.animation='none'; f.style.transition='width .25s ease'; f.style.width=p+'%'; }
        if(pctEl) pctEl.textContent=(pct|0)+'%'+(speed?('  ·  '+speed):'');
        if(etaEl) etaEl.textContent=(eta||'');
      } else {
        // Indeterminate (no Content-Length): animated bar + speed.
        if(pctEl) pctEl.textContent=(speed||'');
        if(etaEl) etaEl.textContent='';
      }
    }catch(e){}
  };
  // (v7) PROCESSING phase: the download finished and SimFleet is extracting the
  // files (the WebView covers SimFleet, so the progress shows here). A
  // "trickle" bar that creeps towards ~95% (the exact extraction % is unknown)
  // and the window closes by itself when the modal is ready.
  var __sfTrickle=null;
  window.__sfProcessing=function(){
    try{
      window.__sfProc=true; window.__sfDownloading=true; window.__sfPart='';
      if(S.mode!=='block'){ window.__sfSet('block'); } else { render(); }
      var etaEl=el('__sfov_eta'); if(etaEl) etaEl.textContent='';
      if(__sfTrickle) return;
      var p=4;
      __sfTrickle=setInterval(function(){
        if(!window.__sfProc){ clearInterval(__sfTrickle); __sfTrickle=null; return; }
        p += (95-p)*0.045;
        var f=el('__sfov_fill'), pctEl=el('__sfov_pct');
        if(f){ f.style.animation='none'; f.style.transition='width .3s ease'; f.style.width=p+'%'; }
        if(pctEl) pctEl.textContent=(p|0)+'%';
      },350);
    }catch(e){}
  };
  // Initial render ('off' mode) → the Cancel button exists from the start.
  try{ render(); document.addEventListener('DOMContentLoaded',function(){ try{render();}catch(e){} }); }catch(e){}
  try{
    window.addEventListener('keydown',function(e){
      if(window.__sfOv&&window.__sfOv.mode==='block'){
        var k=e.key||'';
        if(k==='F5'||((e.ctrlKey||e.metaKey)&&(k==='r'||k==='R'))){ e.preventDefault(); e.stopPropagation(); }
      }
    },true);
  }catch(e){}
})();
"#;

/// (v7) HOSTER browser driver. Decides the overlay mode per page:
///   · captcha present (Turnstile/reCAPTCHA) → `'hint'` "solve the captcha"
///     (does NOT block, so the user can solve it).
///   · `modsfire.com` without captcha → `'block'` (the auto-advance runs there).
///   · rest (get.php, mixdrop…) → `'off'` (the user interacts normally).
/// Also, only on `modsfire.com`, it auto-advances the download button when it has
/// a real `href` (additive JS; it never skips a captcha).
const HOSTER_DRIVER_JS: &str = r#"
(function(){
  function host(){ try{return (location.hostname||'').toLowerCase();}catch(e){return '';} }
  // Only VISIBLE captchas count (Turnstile / reCAPTCHA v2 with a checkbox).
  // reCAPTCHA v3 is INVISIBLE (score-based, only the badge) → nothing to solve
  // → it must NOT show "solve the captcha" (bug reported on mixdrop).
  function visibleCaptcha(){
    try{
      var sel='.cf-turnstile,iframe[src*="challenges.cloudflare.com"],'
        +'.g-recaptcha:not(.grecaptcha-badge),'
        +'iframe[src*="/recaptcha/api2/anchor"],iframe[src*="/recaptcha/enterprise/anchor"]';
      var els=document.querySelectorAll(sel);
      for(var i=0;i<els.length;i++){
        var r=els[i].getBoundingClientRect();
        if(r && r.width>60 && r.height>40) return true;
      }
    }catch(e){}
    return false;
  }
  function isMixdrop(){ var h=host();
    return h.indexOf('mixdrop')!==-1||h.indexOf('xdrop')!==-1||h.indexOf('mdrop')!==-1; }
  // (v8.3) VaultDrop (aerohub): after Turnstile passes the widget is STILL
  // visible ("Success!"), so the real state comes from its #btnDl button:
  // enabled → the user's click is missing (the page wants a real click; it is
  // not automated).
  function isVaultdrop(){ return host().indexOf('vaultdrop.')!==-1; }
  function vaultdropReady(){
    try{ var b=document.getElementById('btnDl'); return !!b && !b.disabled; }catch(e){ return false; }
  }
  function drive(){
    try{
      // (v7) Terminal failure → the overlay already shows the message; leave it.
      if(window.__sfStop){ return; }
      // (v7 fix) The overlay blocks ONLY when the download really STARTED
      // (on_download Requested set __sfDownloading). We do NOT block for being
      // on modsfire.com: that covered the page and stopped the auto-advance /
      // clicks (reported regression — modsfire stopped starting by itself).
      // During the auto-advance the page stays interactive; the overlay appears
      // once the download starts.
      if(window.__sfDownloading){ window.__sfSet('block'); return; }
      // (v8.3) Rust sets `__sfPrep` when the page navigates to ANOTHER domain
      // (the download link): an "about to start" note until it starts. If it
      // hasn't started within 60 s, that is said and the page goes back to the
      // user.
      if(window.__sfPrep){
        if(Date.now()-window.__sfPrep<60000){ window.__sfSet('prep'); return; }
        window.__sfPrep=0; window.__sfNoStart=true;
      }
      if(window.__sfNoStart){ window.__sfSet('hint', window.__sfL.nostart); return; }
      if(isVaultdrop()){
        // Rust sets `__sfPartHint` ("part 2 of 2") when it loads each part.
        var part=window.__sfPartHint?('  ·  '+window.__sfPartHint):'';
        if(vaultdropReady()){ window.__sfSet('hint', window.__sfL.clickvd+part); }
        else if(visibleCaptcha()){ window.__sfSet('hint', window.__sfL.cap+part); }
        else { window.__sfSet('off'); }
        return;
      }
      if(visibleCaptcha()){ window.__sfSet('hint', window.__sfL.cap); }
      else if(isMixdrop()){ window.__sfSet('hint', window.__sfL.click); }
      else { window.__sfSet('off'); }
    }catch(e){}
  }
  try{ drive(); document.addEventListener('DOMContentLoaded',drive); setInterval(drive,400); }catch(e){}
  // (v7 fix, verified live) modsfire REMOVES the button's href on load and
  // only restores it 5 s AFTER a click. The old selector
  // 'a.download-button[href]' NEVER matched on page 1 → deadlock (no href, no
  // click; no click, no href). Fix: a selector WITHOUT [href] + one click to
  // start the countdown (gated by the "Generating…" text so it doesn't click
  // again). Page 2 already has the href → direct click.
  if(host().indexOf('modsfire.com')!==-1){
    var done=false;
    function tick(){
      if(done) return;
      if(window.__sfStop){ done=true; return; }
      var b=document.querySelector('a.download-button');
      if(!b) return;
      var h=b.getAttribute('href');
      if(h && h!=='#'){
        done=true;
        try{ b.click(); }catch(e){ try{ location.href=b.href; }catch(e2){} }
        return;
      }
      if((b.textContent||'').indexOf('Generating')===-1){
        try{ b.click(); }catch(e){}
      }
    }
    var n=0,iv=setInterval(function(){ n++; tick(); if(done||n>60) clearInterval(iv); },500);
    try{ document.addEventListener('DOMContentLoaded',tick); }catch(e){}
  }
})();
"#;

/// (v7) GENERIC embedded browser to download directly from hosters
/// (modsfire, mixdrop, `dl.sceneryaddons.org/get.php?hoster=…`) WITHOUT leaving
/// SimFleet. Replaces the old "open in the system browser".
///
/// Mounts its own WebView2 window with:
///   · network-level ad blocker (same domains as liveries + the hosters'
///     popunder networks) → no ads or "fake download buttons",
///   · popup/popunder blocking (`install_popup_blocker` + `window.open`
///     nulled in the init script),
///   · download capture to `%TEMP%\simfleet-mirror-dl`.
///
/// When the download finishes it emits `embedded-download://finished` with the path;
/// the drop installer (frontend) picks it up, installs it in the correct
/// Community and deletes the temp file. The window closes itself on capturing the
/// file. `modsfire` downloads almost on its own; `mixdrop`/`get.php` may ask for a
/// click or captcha that the user solves in the window.
/// (v7) JS prefix that passes the app's language to the overlay. Only 'es'/'en';
/// anything else ('auto'/'') → the overlay falls back to `navigator.language`.
/// (v7.4.2) Wraps an initialization script so it runs ONLY in the
/// main frame. On Windows, wry injects scripts into ALL frames even if
/// "main frame only" is requested (wry doc: "scripts are always added to subframes
/// regardless of the `for_main_frame_only` option"). So the overlay, the hoster
/// driver and the flightsim.to timer accelerator (which overrides
/// `setTimeout`/`setInterval`) got INSIDE the Cloudflare
/// Turnstile iframe: they injected nodes, a 400 ms poll and altered timers into it →
/// Turnstile detected the tampering and answered "Verification failed" no
/// matter how much the user ticked "I'm human" (mixdrop / get.php / flightsim.to).
/// (19/10) App language (setting `pref_language`), for the overlay.
pub(crate) async fn pref_language(app: &tauri::AppHandle) -> String {
    match app.try_state::<crate::AppState>() {
        Some(state) => sqlx::query_as::<_, (String,)>(
            "SELECT value FROM settings WHERE key='pref_language'",
        )
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|r| r.0)
        .unwrap_or_default(),
        None => String::new(),
    }
}

/// (19/10) Startup script of the flightsim.to pages (download
/// overlay + driver), main frame only.
pub(crate) fn flightsim_init_script(lang: &str) -> String {
    top_frame_only(&format!(
        "{}\n{OVERLAY_JS}\n{LIVERY_DRIVER_JS}",
        lang_prefix(lang)
    ))
}

/// (19/10) Extensions folder (uBlock Origin Lite), if it was prepared.
pub(crate) fn extensions_dir() -> Option<&'static PathBuf> {
    UBOL_DIR.get()
}

/// (19/10) SHARED handling of flightsim.to downloads (liveries
/// window and the flightsim.to embedded in Explore): diverts them to the
/// temp folder, puts/removes the overlay, associates the file with its flightsim.to
/// `file_id` (update tracking) and notifies the front to install it.
pub(crate) fn handle_flightsim_download(
    app_emit: &tauri::AppHandle,
    dl_dir: &Path,
    last_file_page: &Arc<Mutex<Option<String>>>,
    url_jobs: &ExternalJobs,
    webview: &tauri::Webview,
    event: tauri::webview::DownloadEvent<'_>,
) -> bool {
    use tauri::webview::DownloadEvent;
    match event {
        DownloadEvent::Requested { url, destination } => {
            let suggested = destination.file_name().and_then(|n| n.to_str()).map(str::to_string);
            let fname = pick_download_name(suggested.as_deref(), &url);
            let target = dl_dir.join(&fname);
            tracing::info!(target: "livery", "download intercepted: {} → {}", url, target.display());
            // (v8.3) NO blocking overlay (before it covered the web until done):
            // the page stays usable and the download shows in the
            // Downloads panel as one more job, with progress and "cancel".
            let id = uuid::Uuid::new_v4().to_string();
            // (25/10) The flightsim.to CDN is public and supports resuming: SimFleet
            // downloads it (resumes, retries) and the window can be closed
            // without cutting anything. If the CDN asked for the session, it goes through the WebView.
            let direct = is_flightsim_cdn(&url) && !flightsim_webview_only().lock().unwrap().contains(url.as_str());
            if !direct {
                url_jobs.lock().unwrap().insert(url.to_string(), id.clone());
            }
            // (25/10) The direct one saves how to resume it: it can be paused and continues
            // from what was already downloaded, also after restarting SimFleet.
            let spec = direct.then(|| ResumeSpec::Flightsim {
                url: url.to_string(),
                target: target.to_string_lossy().into_owned(),
                src_url: flightsim_source_page(webview, last_file_page),
            });
            if let Some(state) = app_emit.try_state::<crate::AppState>() {
                let downloads = state.downloads.clone();
                let (title, u, job) = (fname.clone(), url.to_string(), id.clone());
                let spec_json = spec.as_ref().and_then(|s| serde_json::to_string(s).ok());
                tauri::async_runtime::spawn(async move {
                    downloads
                        .register_external(job.clone(), title, "flightsim.to".into(), "flightsim.to".into(), u)
                        .await;
                    if spec_json.is_some() {
                        downloads.set_resume(&job, spec_json).await;
                    }
                });
            }
            let _ = app_emit.emit("embedded-download://started", fname.clone());
            if let Some(spec) = spec {
                tracing::info!(target: "livery", "download by SimFleet (direct): {} → {}", url, target.display());
                run_direct(app_emit.clone(), id, spec, Some(webview.label().to_string()));
                return false;
            }
            *destination = target;
        }
        DownloadEvent::Finished { url, path, success } => {
            tracing::info!(target: "livery", "download finished ok={} url={} path={:?}", success, url, path);
            // (25/10) Paused by the user: WebView2 "interrupts" it and wry
            // reports it as if it failed; on resuming the real end arrives.
            if !success {
                let paused = url_jobs
                    .lock()
                    .unwrap()
                    .get(url.as_str())
                    .is_some_and(|id| webview_paused().lock().unwrap().contains(id));
                if paused {
                    return true;
                }
            }
            let job = url_jobs.lock().unwrap().remove(url.as_str());
            let cancelled = job
                .as_deref()
                .is_some_and(|id| external_cancels().lock().unwrap().remove(id));
            if let Some(id) = job.as_deref() {
                let status = if success {
                    HosterStatus::Downloaded
                } else if cancelled {
                    HosterStatus::Cancelled
                } else {
                    HosterStatus::Failed(crate::tr!("livery.downloadFailed"))
                };
                external_job(app_emit, id, status);
            }
            if cancelled {
                if let Some(p) = path {
                    let _ = std::fs::remove_file(p);
                }
                return true;
            }
            if success {
                if let Some(p) = path {
                    let src_url = flightsim_source_page(webview, last_file_page);
                    // The job was already marked as downloaded above.
                    finish_flightsim_file(app_emit, &p, src_url.as_deref(), job.as_deref(), false);
                }
            }
        }
        _ => {}
    }
    true
}

/// (25/10) Is it the public flightsim.to CDN (`cdn.*.flightsim.to`)?
fn is_flightsim_cdn(url: &tauri::Url) -> bool {
    url.host_str().is_some_and(|h| h.starts_with("cdn") && h.ends_with(".flightsim.to"))
}

/// CDN URLs that asked for the browser session: they go through the WebView.
fn flightsim_webview_only() -> &'static Mutex<HashSet<String>> {
    static ONLY: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ONLY.get_or_init(Default::default)
}

/// (v6.2.60) flightsim.to page a download comes from (addon update
/// tracking): the webview's CURRENT URL (covers SPA navigation,
/// which doesn't fire on_navigation) or, failing that, the last file page.
fn flightsim_source_page(webview: &tauri::Webview, last_file_page: &Arc<Mutex<Option<String>>>) -> Option<String> {
    let live = webview
        .url()
        .ok()
        .map(|u| u.to_string())
        .filter(|u| crate::flightsim_track::file_id_from_url(u).is_some());
    live.or_else(|| last_file_page.lock().ok().and_then(|g| g.clone()))
}

/// Already-downloaded flightsim.to file: fixes the extension by signature (in case
/// the CDN serves it without a name), associates it with its `file_id` (update
/// tracking) and notifies the front to install it. `job`: the Downloads one, if
/// SimFleet carries it (direct), to mark it as downloaded.
fn finish_flightsim_file(app: &tauri::AppHandle, path: &Path, src_url: Option<&str>, job: Option<&str>, mark_done: bool) {
    let fixed = fix_archive_extension(path);
    let ps = fixed.to_string_lossy().to_string();
    if let Some(fid) = src_url.and_then(crate::flightsim_track::file_id_from_url) {
        if let Some(state) = app.try_state::<crate::AppState>() {
            if let Ok(mut m) = state.livery_downloads.lock() {
                tracing::info!(target: "livery", "download {} ↔ flightsim file_id={}", ps, fid);
                m.insert(ps.clone(), fid);
            }
        }
    }
    if let Some(id) = job.filter(|_| mark_done) {
        external_job(app, id, HosterStatus::Downloaded);
    }
    let _ = app.emit("livery-download://finished", serde_json::json!({ "path": ps, "job": job }));
}

/// (v8.3) URL of each in-progress flightsim.to download → id of its job in the
/// Downloads panel (filled by `handle_flightsim_download` and read by
/// `install_external_job_progress`).
pub(crate) type ExternalJobs = Arc<Mutex<HashMap<String, String>>>;

/// flightsim.to jobs the user canceled from the Downloads panel:
/// their progress handler cuts the download at the next bytes notification.
fn external_cancels() -> &'static Mutex<HashSet<String>> {
    static CANCELS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CANCELS.get_or_init(Default::default)
}

/// (v8.3) Requests cutting the flightsim.to download of job `id` (no-op if it is not
/// one of them).
pub(crate) fn request_external_cancel(id: &str) {
    external_cancels().lock().unwrap().insert(id.to_string());
}

/// Reports to the Downloads panel's job `id` the state of its download.
fn external_job(app: &tauri::AppHandle, id: &str, status: HosterStatus) {
    let Some(state) = app.try_state::<crate::AppState>() else { return };
    let downloads = state.downloads.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        downloads.hoster_status(&id, status).await;
    });
}

/// (v8.3) Progress of the flightsim.to downloads (embedded web / liveries
/// window) → their Downloads panel job, at most once per second.
/// If the user canceled the job, the download is cut here.
#[cfg(target_os = "windows")]
pub(crate) fn install_external_job_progress(
    win: &tauri::Webview,
    app: tauri::AppHandle,
    url_jobs: ExternalJobs,
) {
    let _ = win.with_webview(move |webview| {
        use std::time::Instant;
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_4;
        use webview2_com::{BytesReceivedChangedEventHandler, DownloadStartingEventHandler};
        use windows_core::{Interface, PWSTR};
        // SAFETY: WebView2 COM API on the UI thread (same pattern as
        // `install_download_progress`).
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else {
                return;
            };
            let Ok(wv4) = core.cast::<ICoreWebView2_4>() else {
                return;
            };
            let handler = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
                let Some(args) = args else { return Ok(()) };
                let op = args.DownloadOperation()?;
                let mut pw = PWSTR::null();
                op.Uri(&mut pw)?;
                let uri = webview2_com::take_pwstr(pw);
                // `handle_flightsim_download` (on_download, which runs earlier)
                // already registered the job for this URL.
                let Some(id) = url_jobs.lock().unwrap().get(&uri).cloned() else {
                    return Ok(());
                };
                // (25/10) Pausable from the panel while it lives.
                track_webview_op(&app, &id, &op);
                let app_state = app.clone();
                let id_state = id.clone();
                let on_state = webview2_com::StateChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(op) = sender else { return Ok(()) };
                    webview_op_state_changed(&app_state, &id_state, &op);
                    Ok(())
                }));
                let mut tok_state: i64 = 0;
                let _ = op.add_StateChanged(&on_state, &mut tok_state);
                let app = app.clone();
                let mut last_bytes: i64 = 0;
                let mut last_t = Instant::now();
                let on_bytes = BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(op) = sender else { return Ok(()) };
                    if external_cancels().lock().unwrap().contains(&id) {
                        let _ = op.Cancel();
                        return Ok(());
                    }
                    let now = Instant::now();
                    let dt = now.duration_since(last_t).as_secs_f64();
                    if dt < 1.0 {
                        return Ok(());
                    }
                    let mut received: i64 = 0;
                    op.BytesReceived(&mut received)?;
                    let mut size: i64 = 0;
                    let _ = op.TotalBytesToReceive(&mut size);
                    let bps = ((received - last_bytes).max(0) as f64 / dt) as u64;
                    last_bytes = received;
                    last_t = now;
                    external_job(
                        &app,
                        &id,
                        HosterStatus::Progress {
                            done: received.max(0) as u64,
                            total: size.max(0) as u64,
                            bps,
                            part: None,
                        },
                    );
                    Ok(())
                }));
                let mut tok: i64 = 0;
                let _ = op.add_BytesReceivedChanged(&on_bytes, &mut tok);
                Ok(())
            }));
            let mut token: i64 = 0;
            let _ = wv4.add_DownloadStarting(&handler, &mut token);
        }
    });
}

fn top_frame_only(js: &str) -> String {
    format!("if (window.top === window.self) {{\n{js}\n}}")
}

fn lang_prefix(lang: &str) -> String {
    let l = if lang == "en" || lang == "es" { lang } else { "" };
    format!("window.__sfLang={l:?};")
}

pub(crate) fn open_hoster_download(
    app: &tauri::AppHandle,
    win_label: String,
    url: String,
    title: String,
    lang: &str,
    parts: Vec<String>,
    password: Option<String>,
) -> Result<(), String> {
    tracing::info!(
        target: "hoster",
        "open_hoster_download → {} ({} parte(s) extra, pw={})",
        url, parts.len(), password.is_some()
    );
    let parsed: tauri::Url = url.parse().map_err(|e| crate::tr!("livery.invalidUrl", e = e))?;

    // That window already exists → navigate + focus (avoids duplicates).
    if let Some(w) = app.get_webview_window(&win_label) {
        let _ = w.navigate(parsed);
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }

    // (v7) ORDERED list of URLs: part 1 (the one that opens the window) + the rest
    // (Skybound multi-part). For the normal case `total == 1`.
    let urls: Vec<String> = {
        let mut v = Vec::with_capacity(parts.len() + 1);
        v.push(url.clone());
        v.extend(parts);
        v
    };
    let total = urls.len();
    let multipart = total > 1;

    // Temporary folder PER JOB (subfolder with the window's label): isolates
    // the parts from other concurrent downloads so they can be joined without mixing.
    // It still contains "simfleet-mirror-dl" → the frontend recognizes it and the
    // startup purge deletes it recursively.
    let dl_dir = hoster_dl_dir(&win_label);
    let _ = std::fs::create_dir_all(&dl_dir);
    let dl_dir_cb = dl_dir.clone();

    let app_emit = app.clone();
    let label_close = win_label.clone();
    // For the overlay's ✕ button (cancel download + close the window).
    let app_cancel = app.clone();
    let label_cancel = win_label.clone();
    let dl_dir_cancel = dl_dir.clone();

    // Multi-part progress state: files already downloaded + index of the part
    // in progress. Shared with the download callback (all on the UI thread,
    // but the `Mutex` keeps the borrow simple between invocations of the `Fn`).
    let mp_files: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let mp_idx: Arc<Mutex<usize>> = Arc::new(Mutex::new(0usize));
    let mp_idx_pl = mp_idx.clone();
    let job_label = win_label.clone();
    let job_idx = mp_idx.clone();
    // (v8.3) Domain of the page loaded in the window (noted by on_page_load):
    // navigating to ANOTHER domain from it is usually the download link.
    let page_host: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let page_host_pl = page_host.clone();
    // (v8.3) Automatic resumes of the WebView2 download (counted by
    // `install_download_job_progress`): a "failed" followed by a resume
    // is not a failure.
    let resumes: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let resumes_dl = resumes.clone();
    let urls_cb = urls.clone();
    // (v8.3) Direct URLs that reqwest couldn't download without the browser
    // session (401/403 on the first attempt): they are retried in the WebView.
    let webview_only: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    // (v8.3) What is needed to launch a download via reqwest, shared by
    // `on_download` (R2) and `on_navigation` (VaultDrop CDN).
    let direct = DirectCtx {
        app: app.clone(),
        label: win_label.clone(),
        dir: dl_dir.clone(),
        files: mp_files.clone(),
        idx: mp_idx.clone(),
        urls: urls.clone(),
        password: password.clone(),
        webview_only: webview_only.clone(),
    };

    // SimFleet overlay + hoster driver (block/auto-advance/captcha),
    // with the app's language injected.
    let hoster_init = top_frame_only(&format!(
        "{}\n{OVERLAY_JS}\n{HOSTER_DRIVER_JS}",
        lang_prefix(lang)
    ));

    let mut builder = WebviewWindowBuilder::new(app, &win_label, WebviewUrl::External(parsed))
        .initialization_script(hoster_init.as_str())
        .title(title)
        // (v7.1) FLOATING window smaller than the main one. It is OWNED by the
        // `main` window (set below, before `build`) → it stays ALWAYS
        // on top of SimFleet but NOT on top of the rest of the Windows apps, so the
        // user can keep using their PC while the download runs. (Before it
        // was `always_on_top` = it went over EVERYTHING and blocked the monitor.)
        .inner_size(1024.0, 720.0)
        .min_inner_size(820.0, 560.0)
        .center()
        .focused(true)
        // (v7) NO decorations → no system minimize/maximize/close
        // buttons; it behaves like a SimFleet popout (closed with the overlay's ✕
        // or on its own when done).
        .decorations(false)
        // (v7.4.2) No `.user_agent(CHROME_UA)`: with the fake UA, mixdrop's
        // human verification failed in a loop (see `CHROME_UA`).
        // Same blank-render fix as in liveries.
        .disable_drag_drop_handler()
        // (v7) Intercepts the ✕ button sentinel: cancels the download (deletes
        // the temp file) and closes the window. Also logs the navigation.
        .on_navigation(move |url| {
            let us = url.as_str();
            if us.contains("cancel.simfleet.invalid") {
                tracing::info!(target: "hoster", "cancel download (✕) → closing window");
                hoster_job(&app_cancel, &label_cancel, HosterStatus::Cancelled);
                let _ = std::fs::remove_dir_all(&dl_dir_cancel);
                if let Some(w) = app_cancel.get_webview_window(&label_cancel) {
                    let _ = w.close();
                }
                return false;
            }
            tracing::info!(target: "hoster", "webview navigates → {}", us);
            // (25/10) The VaultDrop CDN's error page sent its text
            // (see on_page_load): it is shown in the window and in Downloads.
            if us.contains("msg.simfleet.invalid") {
                let said = url
                    .query_pairs()
                    .find(|(k, _)| k == "t")
                    .map(|(_, v)| v.into_owned())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| crate::tr!("livery.hostNoText"));
                tracing::warn!(target: "hoster", "VaultDrop did not deliver the file: {said}");
                show_hoster_failure(&app_cancel, &label_cancel, &crate::tr!("livery.hostSaid", msg = said));
                return false;
            }
            // (v8.3) Navigating to ANOTHER domain from the hoster page is usually
            // the download link, which the server takes a while to send (VaultDrop
            // 5–15 s) → "the download is about to start" notice on the
            // current page. If it was another page, this one replaces it and the notice goes away.
            let current = page_host.lock().unwrap().clone();
            let target = url.host_str().map(str::to_string);
            if current.is_some() && target.is_some() && current != target {
                if let Some(w) = app_cancel.get_webview_window(&label_cancel) {
                    tauri::async_runtime::spawn(async move {
                        let _ = w.eval(
                            "window.__sfPrep=Date.now();window.__sfNoStart=false;\
                             if(window.__sfSet)window.__sfSet('prep');",
                        );
                    });
                }
            }
            true
        })
        .on_page_load(move |w, payload| {
            tracing::info!(
                target: "hoster",
                "webview page_load {:?} → {}", payload.event(), payload.url()
            );
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                *page_host_pl.lock().unwrap() = payload.url().host_str().map(str::to_string);
                // (25/10) VaultDrop's final link loaded a page instead of
                // downloading the file (limit, expired or already used link): its
                // text comes back through a sentinel navigation.
                if is_vaultdrop_cdn(payload.url()) {
                    let _ = w.eval(
                        "location.href='https://msg.simfleet.invalid/?t='+encodeURIComponent(\
                         ((document.body&&document.body.innerText)||'').trim().slice(0,300));",
                    );
                }
            }
            // (v8.3) Multi-part: "part X of N" for the driver's hint
            // (VaultDrop asks for a user click on each part).
            if multipart && matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                let i = *mp_idx_pl.lock().unwrap();
                let label = crate::tr!("livery.partOf", i = i + 1, total = total);
                let _ = w.eval(&format!("window.__sfPartHint={label:?};"));
            }
        })
        .on_download(move |webview, event| {
            use tauri::webview::DownloadEvent;
            match event {
                DownloadEvent::Requested { url, destination } => {
                    let idx = *mp_idx.lock().unwrap();
                    let part_label = if multipart {
                        crate::tr!("livery.partOf", i = idx + 1, total = total)
                    } else {
                        String::new()
                    };
                    // (v7) The download STARTED → we block the screen + label.
                    let js = format!(
                        "window.__sfPart={part_label:?};window.__sfDownloading=true;\
                         if(window.__sfSet)window.__sfSet('block');"
                    );
                    let _ = webview.eval(&js);
                    // (v8.3) And the window is MOVED out of the way: it keeps downloading
                    // hidden and the progress shows in the Downloads panel.
                    if let Some(w) = app_emit.get_webview_window(&label_close) {
                        let _ = w.hide();
                    }
                    hoster_job(
                        &app_emit,
                        &label_close,
                        HosterStatus::Progress {
                            done: 0,
                            total: 0,
                            bps: 0,
                            part: (!part_label.is_empty()).then(|| part_label.clone()),
                        },
                    );

                    // (v8.3) Real name proposed by the server (WebView2 takes it
                    // from the Content-Disposition), otherwise the URL's.
                    let suggested = destination
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_string);
                    let single_name = pick_download_name(suggested.as_deref(), &url);
                    let in_webview = webview_only.lock().unwrap().contains(url.as_str());

                    if is_direct_download_url(url.as_str()) && !in_webview {
                        // (v7) DIRECT URL (presigned R2) → `reqwest` downloads it
                        // (resumes + retries): WebView2's downloader hangs on
                        // large files (it cut off at ~1.5 GB).
                        // We CANCEL the WebView2 download (return false) and the
                        // async task does it, which on finishing advances/joins.
                        // Multi-part: sequential name (we join by signature/order).
                        // 1 file: we keep the real name/extension (so a loose
                        // .exe/.msi installer isn't lost in the join).
                        let target = if multipart {
                            dl_dir_cb.join(format!("sf-part-{idx:03}.bin"))
                        } else {
                            dl_dir_cb.join(&single_name)
                        };
                        tracing::info!(
                            target: "hoster",
                            "DIRECT download [{}/{}] via reqwest: {} → {}",
                            idx + 1, total, url, target.display()
                        );
                        let _ = app_emit
                            .emit("embedded-download://started", crate::tr!("livery.part", i = idx + 1));
                        direct.spawn(url.to_string(), target, part_label, !multipart);
                        return false;
                    }

                    // WebView2 (SceneryAddons/Simplaza get.php flow): native
                    // download as always.
                    let fname = if multipart {
                        format!("sf-part-{idx:03}.bin")
                    } else {
                        single_name
                    };
                    let target = dl_dir_cb.join(&fname);
                    tracing::info!(
                        target: "hoster",
                        "download intercepted [{}/{}]: {} → {}",
                        idx + 1, total, url, target.display()
                    );
                    let _ = app_emit.emit("embedded-download://started", fname.clone());
                    *destination = target;
                }
                DownloadEvent::Finished { url, path, success } => {
                    tracing::info!(
                        target: "hoster",
                        "download finished ok={} url={} path={:?}", success, url, path
                    );
                    // Direct URLs (R2) are handled by the reqwest task —
                    // we ignore their Finished (WebView2 canceled it). Except the
                    // ones passed to the WebView for requiring a session (v8.3).
                    if is_direct_download_url(url.as_str())
                        && !webview_only.lock().unwrap().contains(url.as_str())
                    {
                        return true;
                    }
                    if !success {
                        // We don't leave the window hanging: we show the failure.
                        // (v8.3) But wry reports "failed" as soon as WebView2
                        // INTERRUPTS the download, and right afterwards
                        // `install_download_job_progress` may resume it (the
                        // VaultDrop CDN cuts large files): we wait a
                        // bit and it's only a failure if there was no resume.
                        let seen = resumes_dl.load(Ordering::SeqCst);
                        let resumes2 = resumes_dl.clone();
                        let app2 = app_emit.clone();
                        let label2 = label_close.clone();
                        // (25/10) Paused by the user: not a failure.
                        let job_id = label_close.strip_prefix("hoster-dl-").unwrap_or(&label_close).to_string();
                        if webview_paused().lock().unwrap().contains(&job_id) {
                            return true;
                        }
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(2500)).await;
                            if webview_paused().lock().unwrap().contains(&job_id) {
                                return;
                            }
                            if resumes2.load(Ordering::SeqCst) > seen {
                                tracing::info!(target: "hoster", "download interrupted and resumed");
                                return;
                            }
                            tracing::warn!(target: "hoster", "WebView2 download failed (ok=false)");
                            show_hoster_failure(&app2, &label2, &crate::tr!("livery.downloadFailed"));
                        });
                        return true;
                    }
                    let Some(p) = path else {
                        return true;
                    };
                    if multipart {
                        advance_after_part(
                            p, &mp_files, &mp_idx, &urls_cb, &dl_dir_cb, &app_emit, &label_close,
                            password.as_deref(),
                        );
                    } else {
                        // Normal case (1 file, get.php flow): fixes the
                        // extension by SIGNATURE (a `d.php.zip` that is actually .rar),
                        // shows "processing…" in the overlay and emits {path,
                        // window, password} to install + close the window.
                        let fixed = fix_archive_extension(&p);
                        if let Some(w) = app_emit.get_webview_window(&label_close) {
                            let _ = w.eval("if(window.__sfProcessing)window.__sfProcessing();");
                        }
                        hoster_job(&app_emit, &label_close, HosterStatus::Downloaded);
                        let _ = app_emit.emit(
                            "embedded-download://finished",
                            serde_json::json!({
                                "path": fixed.to_string_lossy(),
                                "window": label_close.clone(),
                                "password": password.as_deref(),
                            }),
                        );
                    }
                }
                _ => {}
            }
            true
        });
    // (v7) uBlock Origin Lite: if the extension is ready, we load it in this
    // window → kills the hosters' ads (mixdrop, etc.) with EasyList,
    // much better than the hand-made domain list.
    if let Some(dir) = UBOL_DIR.get() {
        builder = builder.browser_extensions_enabled(true).extensions_path(dir);
    }
    // (v7.1) OWNED by the main window → on top of SimFleet but NOT on top
    // of the rest of the Windows apps (the user can use their PC while it downloads).
    if let Some(main_win) = app.get_webview_window("main") {
        builder = builder.parent(&main_win).map_err(|e| e.to_string())?;
    }
    let win = builder.build().map_err(|e| e.to_string())?;

    // Ad blocker (network) + NATIVE popup blocking + real download progress.
    // Best-effort; if it fails, the download keeps working, just with more
    // ads / no progress bar.
    #[cfg(target_os = "windows")]
    {
        install_web_guards(win.as_ref(), true);
        install_download_progress(win.as_ref());
        install_download_job_progress(win.as_ref(), app.clone(), job_label, job_idx, total, resumes);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = &win;

    tracing::info!(target: "hoster", "download browser opened → {}", url);
    Ok(())
}

/// (v6.2.66 / v7) Network + window guards for a WebView2 window, in ONE
/// `with_webview` (avoids registering two COM closures separately).
///
///   · **Ad blocker (always)**: answers 403 to known ad/
///     tracking/popunder domains (`is_ad_url`) + flightsim.to's ad
///     endpoint. It does NOT touch the DOM (that broke hydration); it cuts the
///     ad's download at the root — so the "fake download buttons"
///     and popunder scripts don't even load.
///   · **Popup blocker (only if `block_new_windows`)**: ALWAYS cancels the
///     opening of new windows (`window.open`, `target="_blank"`, the hosters'
///     popunders). If the destination is NOT an ad, it navigates to it in the
///     SAME window (a legitimate download that opened in a tab). It is
///     NATIVE → invisible to the page's JS, so it doesn't trigger the
///     anti-tamper detection of modsfire/rapidgator (which left the page
///     blank when `window.open` was overridden from JS). Liveries leave it at
///     `false` (behavior identical to the usual).
#[cfg(target_os = "windows")]
pub(crate) fn install_web_guards(win: &tauri::Webview, block_new_windows: bool) {
    let _ = win.with_webview(move |webview| {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Settings3, ICoreWebView2_2, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        };
        use webview2_com::{NewWindowRequestedEventHandler, WebResourceRequestedEventHandler};
        use windows_core::{w, Interface, PWSTR};
        // SAFETY: WebView2 COM API on the UI thread (same pattern as in
        // `run()` to disable the accelerator keys).
        unsafe {
            let controller = webview.controller();
            let Ok(core) = controller.CoreWebView2() else {
                return;
            };
            // ── (v7) Hoster download window: disable F5/Ctrl+R and the
            // context menu → a refresh/back does NOT interrupt the auto-advance or
            // the download token (which is single-use). Only on hosters
            // (`block_new_windows`), not on liveries (the user navigates there).
            if block_new_windows {
                if let Ok(settings) = core.Settings() {
                    let _ = settings.SetAreDefaultContextMenusEnabled(false);
                    if let Ok(s3) = settings.cast::<ICoreWebView2Settings3>() {
                        let _ = s3.SetAreBrowserAcceleratorKeysEnabled(false);
                    }
                }
            }
            // ── Ad blocker ────────────────────────────────────────────────
            // (v7.4.2) Filters ONLY for the ad domains. Before it was
            // `*` → ALL requests (including those of the
            // Cloudflare challenge) went through this handler; now the rest of the network
            // is untouched and the page behaves as in a normal Edge.
            for pattern in AD_HOSTS
                .iter()
                .map(|h| format!("*{h}*"))
                .chain(std::iter::once(format!("*{FSTO_ADS_PATH}*")))
            {
                let pattern = windows_core::HSTRING::from(pattern);
                let _ = core.AddWebResourceRequestedFilter(
                    &pattern,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                );
            }
            let env = core
                .cast::<ICoreWebView2_2>()
                .ok()
                .and_then(|c2| c2.Environment().ok());
            let handler = WebResourceRequestedEventHandler::create(Box::new(move |_wv, args| {
                if let Some(args) = args {
                    if let Ok(req) = args.Request() {
                        let mut pw = PWSTR::null();
                        if req.Uri(&mut pw).is_ok() {
                            let uri = webview2_com::take_pwstr(pw);
                            if is_ad_url(&uri) {
                                if let Some(env) = env.as_ref() {
                                    if let Ok(resp) = env.CreateWebResourceResponse(
                                        None,
                                        403,
                                        w!("Blocked"),
                                        w!(""),
                                    ) {
                                        let _ = args.SetResponse(&resp);
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_WebResourceRequested(&handler, &mut token);

            // ── Popup blocker (opt-in) ────────────────────────────────────
            // Cancels ONLY new windows to ad domains
            // (popunders). NON-ad windows are let through as is: if
            // a legitimate download opens in a new tab, WebView2 handles it and
            // `on_download` captures it anyway. (Before we navigated the main
            // window to the destination, but that lost the `referer`/session and
            // broke token-gated downloads like modsfire's → "nothing
            // happens". Popunders are also killed at the network level since their
            // scripts (hai8g, xadsmart, …) are on the block list.)
            if block_new_windows {
                let popup = NewWindowRequestedEventHandler::create(Box::new(move |_wv, args| {
                    if let Some(args) = args {
                        let mut pw = PWSTR::null();
                        if args.Uri(&mut pw).is_ok() {
                            let uri = webview2_com::take_pwstr(pw);
                            if is_ad_url(&uri) {
                                let _ = args.SetHandled(true.into());
                            }
                        }
                    }
                    Ok(())
                }));
                let mut token2 = 0i64;
                let _ = core.add_NewWindowRequested(&popup, &mut token2);
            }
        }
    });
}

/// (v7) REAL progress of the WebView2 download → pushes it to the overlay
/// (`window.__sfProgress(pct, "speed")`). Hooks into the native
/// `DownloadStarting` event (which wry already uses to capture the download) WITHOUT touching
/// `Handled`/`ResultFilePath`/`Cancel` — it only reads the operation and its
/// `BytesReceivedChanged`. Everything runs on the UI thread, so the speed
/// is computed with captured state (Δbytes/Δt) without locks. Verified against
/// webview2-com 0.38.2.
#[cfg(target_os = "windows")]
pub(crate) fn install_download_progress(win: &tauri::Webview) {
    let _ = win.with_webview(move |webview| {
        use std::time::Instant;
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2, ICoreWebView2ExecuteScriptCompletedHandler, ICoreWebView2_4,
        };
        use webview2_com::{BytesReceivedChangedEventHandler, DownloadStartingEventHandler};
        use windows_core::{Interface, HSTRING};
        // SAFETY: WebView2 COM API on the UI thread (same pattern as
        // `install_web_guards`).
        unsafe {
            let controller = webview.controller();
            let Ok(core) = controller.CoreWebView2() else {
                return;
            };
            let Ok(wv4) = core.cast::<ICoreWebView2_4>() else {
                return;
            };
            // Clone of the core to call ExecuteScript from the bytes callback
            // (robust against `sender == None`).
            let core_cb: ICoreWebView2 = core.clone();
            let handler = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
                let Some(args) = args else { return Ok(()) };
                let op = args.DownloadOperation()?;
                let core_js = core_cb.clone();
                // Speed state — the FnMut closure mutates it between ticks.
                let mut last_bytes: i64 = 0;
                let mut last_t = Instant::now();
                let on_bytes =
                    BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                        let Some(op) = sender else { return Ok(()) };
                        let mut received: i64 = 0;
                        op.BytesReceived(&mut received)?;
                        let mut total: i64 = 0;
                        let _ = op.TotalBytesToReceive(&mut total); // -1/0 if there is no Content-Length
                                                                    // Throttle ~4 Hz: not pushed on every buffer.
                        let now = Instant::now();
                        let dt = now.duration_since(last_t).as_secs_f64();
                        if dt < 0.25 {
                            return Ok(());
                        }
                        let bps = (received - last_bytes) as f64 / dt;
                        last_bytes = received;
                        last_t = now;
                        let pct: f64 = if total > 0 {
                            (received as f64 / total as f64) * 100.0
                        } else {
                            -1.0 // indeterminate
                        };
                        let eta = if total > 0 && bps > 1.0 {
                            fmt_eta((total - received) as f64 / bps)
                        } else {
                            String::new()
                        };
                        let js = format!(
                            "window.__sfProgress&&window.__sfProgress({:.1},'{}','{}')",
                            pct,
                            fmt_speed(bps),
                            eta
                        );
                        let _ = core_js.ExecuteScript(
                            &HSTRING::from(js),
                            None::<&ICoreWebView2ExecuteScriptCompletedHandler>,
                        );
                        Ok(())
                    }));
                let mut tok: i64 = 0;
                let _ = op.add_BytesReceivedChanged(&on_bytes, &mut tok);
                Ok(())
            }));
            let mut token: i64 = 0;
            let _ = wv4.add_DownloadStarting(&handler, &mut token);
        }
    });
}

/// (v8.3) Progress of the WebView2 download of a HOSTER window → Downloads
/// panel job (the window is hidden while it downloads). Same hook
/// as `install_download_progress` (another `DownloadStarting` handler), with at
/// most one notification per second. `idx`/`total` give "part X of N".
///
/// It also RESUMES the download by itself if WebView2 interrupts it due to network/server
/// and it can be done (up to 5 times): the VaultDrop CDN cut a 1 GB file
/// at 74 %. Each resume adds to `resumes` (see `on_download` → Finished).
#[cfg(target_os = "windows")]
fn install_download_job_progress(
    win: &tauri::Webview,
    app: tauri::AppHandle,
    label: String,
    idx: Arc<Mutex<usize>>,
    total: usize,
    resumes: Arc<AtomicU64>,
) {
    let _ = win.with_webview(move |webview| {
        use std::time::Instant;
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_4, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED,
            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED,
            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN, COREWEBVIEW2_DOWNLOAD_STATE,
            COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
        };
        use webview2_com::{
            BytesReceivedChangedEventHandler, DownloadStartingEventHandler, StateChangedEventHandler,
        };
        use windows_core::{Interface, BOOL};
        const MAX_RESUMES: u32 = 5;
        // SAFETY: WebView2 COM API on the UI thread (same pattern as
        // `install_download_progress`).
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else {
                return;
            };
            let Ok(wv4) = core.cast::<ICoreWebView2_4>() else {
                return;
            };
            let handler = DownloadStartingEventHandler::create(Box::new(move |_wv, args| {
                let Some(args) = args else { return Ok(()) };
                let op = args.DownloadOperation()?;
                let app = app.clone();
                let label = label.clone();
                // (25/10) Pausable from the Downloads panel while it lives.
                let job_id = label.strip_prefix("hoster-dl-").unwrap_or(&label).to_string();
                track_webview_op(&app, &job_id, &op);
                let app_state = app.clone();
                let part = if total > 1 {
                    let i = *idx.lock().unwrap();
                    Some(crate::tr!("livery.partOf", i = i + 1, total = total))
                } else {
                    None
                };
                let mut last_bytes: i64 = 0;
                let mut last_t = Instant::now();
                let on_bytes = BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(op) = sender else { return Ok(()) };
                    let now = Instant::now();
                    let dt = now.duration_since(last_t).as_secs_f64();
                    if dt < 1.0 {
                        return Ok(());
                    }
                    let mut received: i64 = 0;
                    op.BytesReceived(&mut received)?;
                    let mut size: i64 = 0;
                    let _ = op.TotalBytesToReceive(&mut size); // -1/0 sin Content-Length
                    let bps = ((received - last_bytes).max(0) as f64 / dt) as u64;
                    last_bytes = received;
                    last_t = now;
                    hoster_job(
                        &app,
                        &label,
                        HosterStatus::Progress {
                            done: received.max(0) as u64,
                            total: size.max(0) as u64,
                            bps,
                            part: part.clone(),
                        },
                    );
                    Ok(())
                }));
                let mut tok: i64 = 0;
                let _ = op.add_BytesReceivedChanged(&on_bytes, &mut tok);

                let resumes = resumes.clone();
                let mut attempts: u32 = 0;
                let on_state = StateChangedEventHandler::create(Box::new(move |sender, _| {
                    let Some(op) = sender else { return Ok(()) };
                    webview_op_state_changed(&app_state, &job_id, &op);
                    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                    op.State(&mut state)?;
                    if state != COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                        return Ok(());
                    }
                    let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                    let _ = op.InterruptReason(&mut reason);
                    let mut can = BOOL::default();
                    let _ = op.CanResume(&mut can);
                    let by_user = reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED
                        || reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
                        || reason == COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN;
                    tracing::warn!(
                        target: "hoster",
                        "WebView2 download interrupted (reason {}, resumable={}, attempt {}/{})",
                        reason.0, can.as_bool(), attempts, MAX_RESUMES
                    );
                    if !by_user && can.as_bool() && attempts < MAX_RESUMES {
                        attempts += 1;
                        match op.Resume() {
                            Ok(()) => {
                                resumes.fetch_add(1, Ordering::SeqCst);
                            }
                            Err(e) => tracing::warn!(target: "hoster", "could not resume: {e}"),
                        }
                    }
                    Ok(())
                }));
                let mut tok2: i64 = 0;
                let _ = op.add_StateChanged(&on_state, &mut tok2);
                Ok(())
            }));
            let mut token: i64 = 0;
            let _ = wv4.add_DownloadStarting(&handler, &mut token);
        }
    });
}

/// Formats a speed in B/s → "12.3 MB/s" / "540 KB/s" / "60 B/s".
fn fmt_speed(bytes_per_sec: f64) -> String {
    let b = bytes_per_sec.max(0.0);
    if b >= 1_048_576.0 {
        format!("{:.1} MB/s", b / 1_048_576.0)
    } else if b >= 1_024.0 {
        format!("{:.0} KB/s", b / 1_024.0)
    } else {
        format!("{:.0} B/s", b)
    }
}

/// Formats remaining seconds → "ETA 1h 5m" / "ETA 2m 10s" / "ETA 45s".
fn fmt_eta(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("ETA {}h {}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("ETA {}m {}s", s / 60, s % 60)
    } else {
        format!("ETA {}s", s)
    }
}

/// Does the URL point to an ad/tracking domain? Conservative list: only
/// known ad/analytics networks + flightsim.to's ad endpoint.
/// It does NOT block flightsim.to's own content/CDN/API.
#[cfg(target_os = "windows")]
fn is_ad_url(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    if AD_HOSTS.iter().any(|h| u.contains(h)) {
        return true;
    }
    // flightsim.to's own ad endpoint.
    u.contains(FSTO_ADS_PATH)
}

/// flightsim.to's own ad endpoint (also blocked).
#[cfg(target_os = "windows")]
const FSTO_ADS_PATH: &str = "flightsim.to/backend/ads/";

/// Ad / tracking / popunder domains blocked in the embedded
/// browsers (see `install_web_guards`).
#[cfg(target_os = "windows")]
const AD_HOSTS: &[&str] = &[
    "googlesyndication.com",
    "doubleclick.net",
    "googleadservices.com",
    "googletagservices.com",
    // (v7) NOTE: `googletagmanager.com` (gtag) and `google-analytics.com` are NOT
    // blocked — they are ANALYTICS, not ads, and some hosters
    // (modsfire: `alt095.js`) call `gtag()` unguarded and BREAK if it
    // isn't there → the download button goes dead and "nothing happens" on clicking.
    // Blocking them removes no visible ad; it does break downloads.
    "adservice.google",
    "adnxs.com",
    "amazon-adsystem.com",
    "pubmatic.com",
    "rubiconproject.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "scorecardresearch.com",
    "moatads.com",
    "adform.net",
    "adsafeprotected.com",
    "aniview.com",
    "pub.network",
    "sekindo.com",
    "3lift.com",
    "casalemedia.com",
    "openx.net",
    "smartadserver.com",
    "teads.tv",
    "yieldmo.com",
    "sharethrough.com",
    "bidswitch.net",
    "onetag.com",
    "gumgum.com",
    "indexww.com",
    "adsrvr.org",
    "quantserve.com",
    // (v7) Popunder / ad networks of the file HOSTERS
    // (modsfire, mixdrop and similar). Blocking them at the network level kills
    // the popunders and the "fake download buttons" at the root — the
    // ad script never gets to load. NONE is a captcha:
    // reCAPTCHA (google.com/recaptcha, gstatic) and Cloudflare Turnstile
    // (challenges.cloudflare.com) are NOT here, so they can be solved.
    "hai8g.com",
    "crn77.com",
    "xadsmart.com",
    "greatdexchange.com",
    "snigelweb.com",
    "playwire.com",
    "intergient.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "hilltopads.com",
    "hilltopads.net",
    "adsterra.com",
    "clickadu.com",
    "exoclick.com",
    "juicyads.com",
    "mgid.com",
    "poptm.com",
    "onclickalgo.com",
    "highperformanceformat.com",
    "profitabledisplaynetwork.com",
    "adnium.com",
    "trafficjunky.com",
    "adcash.com",
    // (v7) DELIVERY/serving domains — the missing key:
    // mixdrop/hosters do NOT serve the popunders from the BRAND domain
    // (exoclick.com) but from these. Blocking the brand didn't block
    // the ad. (Verified in the adblock research.)
    "realsrv.com",
    "exdynsrv.com",
    "exosrv.com",
    "exv6.com",
    "magsrv.com",
    "orbsrv.com",
    "optnx.com",
    "onclckds.com",
    "propu.net",
    "propellerpops.com",
    "propellerclick.com",
    "monetag.com",
    "ad-maven.com",
    "admaven.com",
    "pxlad.io",
    "grptaam.com",
    "tsyndicate.com",
    "trafficstars.com",
    "twinred.com",
    "clickadilla.com",
    "bidvertiser.com",
    "bdtcdn.com",
    "revenuehits.com",
    "galaksion.com",
    "richads.com",
    "yllix.com",
    "adbutler.com",
    "adskeeper.com",
    "coinzilla.com",
    "czilladx.com",
    "cointraffic.io",
    "media.net",
    "revcontent.com",
    "adspyglass.com",
    // (v7) Seen live on mixdrop (the stable ones; the random/rotating ones
    // are covered by uBlock Origin Lite with EasyList).
    "network-n.com",
    "work-n.com",
    "btloader.com",
    "hadronid.net",
    "bounceexchange.com",
    "snigelweb.com",
];

fn download_filename(url: &tauri::Url) -> String {
    let raw = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .unwrap_or("")
        .to_string();
    let sanitized: String = raw
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .filter(|c| !c.is_control())
        .collect();
    // Keeps the extension if it is a known file (archive OR installer);
    // if there isn't a clear one, assumes `.zip`.
    let known_ext = sanitized
        .rsplit('.')
        .next()
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "zip" | "rar" | "7z" | "exe" | "msi" | "msix" | "msixbundle" | "appx"
            )
        })
        .unwrap_or(false);
    if sanitized.is_empty() {
        format!("livery-{}.zip", now_secs())
    } else if known_ext {
        sanitized
    } else {
        format!("{}.zip", sanitized.trim_end_matches('.'))
    }
}

/// (v8.3) Name of the downloaded file: the one the server proposes (WebView2
/// takes it from the `Content-Disposition`, e.g. VaultDrop "addon-v1.2-aerohub.7z")
/// if it has a known extension; otherwise, the one deduced from the URL.
fn pick_download_name(suggested: Option<&str>, url: &tauri::Url) -> String {
    if let Some(s) = suggested {
        let clean: String = s
            .chars()
            .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
            .filter(|c| !c.is_control())
            .collect();
        let known = clean.contains('.')
            && clean.rsplit('.').next().is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "zip" | "rar" | "7z" | "exe" | "msi" | "msix" | "msixbundle" | "appx"
                )
            });
        if known {
            return clean;
        }
    }
    download_filename(url)
}

/// (v8.3) Prefix of the `fetch_direct_to_file` error when the server
/// rejects the download without the browser session (401/403 on the first attempt,
/// no bytes): the link is retried inside the WebView, which does have it.
const AUTH_FALLBACK: &str = "AUTH:";
/// Error of a direct download that the user canceled.
const CANCELLED: &str = "cancelado";
/// (25/10) `fetch_direct_to_file` error when the user paused it: what was already
/// downloaded stays so it can continue from there.
const PAUSED: &str = "pausado";

/// (25/10) SimFleet direct downloads that are paused: their byte loop
/// stops without deleting what was already downloaded.
fn direct_pauses() -> &'static Mutex<HashSet<String>> {
    static P: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// (25/10) Direct downloads with a live task: another one is not launched on the
/// same file until this one finishes (pause and resume right away).
fn direct_running() -> &'static Mutex<HashSet<String>> {
    static R: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

struct RunGuard(String);

impl RunGuard {
    fn new(id: &str) -> Self {
        direct_running().lock().unwrap().insert(id.to_string());
        Self(id.to_string())
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        direct_running().lock().unwrap().remove(&self.0);
    }
}

/// (25/10) How to resume a SimFleet direct download: it is saved with its
/// job (`download_jobs.resume`) to resume it after a pause, a failure or a
/// restart, from what was already downloaded.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum ResumeSpec {
    /// flightsim.to file (embedded web or liveries window).
    Flightsim { url: String, target: String, src_url: Option<String> },
    /// A hoster file with a direct link (presigned R2).
    HosterFile { url: String, target: String, label: String, password: Option<String> },
}

impl ResumeSpec {
    fn target(&self) -> &str {
        match self {
            ResumeSpec::Flightsim { target, .. } | ResumeSpec::HosterFile { target, .. } => target,
        }
    }
}

/// (25/10) Partial file of a direct download (so it isn't purged).
pub(crate) fn resume_target(spec_json: &str) -> Option<PathBuf> {
    serde_json::from_str::<ResumeSpec>(spec_json).ok().map(|s| PathBuf::from(s.target()))
}

/// Saves in job `id` how to resume its download.
fn remember_resume(app: &tauri::AppHandle, id: &str, spec: &ResumeSpec) {
    let Some(state) = app.try_state::<crate::AppState>() else { return };
    let downloads = state.downloads.clone();
    let (id, json) = (id.to_string(), serde_json::to_string(spec).ok());
    tauri::async_runtime::spawn(async move {
        downloads.set_resume(&id, json).await;
    });
}

/// (25/10) Pauses the direct download of job `id` (cuts at the next
/// block of bytes; what was downloaded stays).
pub(crate) fn pause_direct(id: &str) {
    direct_pauses().lock().unwrap().insert(id.to_string());
}

/// (25/10) Resumes (or retries) the direct download of job `id` from what was
/// already downloaded. `false` if how to resume it isn't understood.
pub(crate) fn resume_direct(app: &tauri::AppHandle, id: &str, spec_json: &str) -> bool {
    let Ok(spec) = serde_json::from_str::<ResumeSpec>(spec_json) else { return false };
    direct_pauses().lock().unwrap().remove(id);
    external_cancels().lock().unwrap().remove(id);
    run_direct(app.clone(), id.to_string(), spec, None);
    true
}

/// (25/10) The direct download of job `id` will no longer be resumed (canceled
/// or removed from the list while paused): the downloaded part goes away.
pub(crate) fn forget_direct(id: &str, spec_json: &str) {
    direct_pauses().lock().unwrap().remove(id);
    if let Ok(spec) = serde_json::from_str::<ResumeSpec>(spec_json) {
        if !direct_running().lock().unwrap().contains(id) {
            let _ = std::fs::remove_file(spec.target());
        }
    }
}

/// (25/10) Downloads (or keeps downloading) a SimFleet direct download and, on
/// finishing, sends it to install like its original flow. `retry_label`: the
/// flightsim.to web it came from, in case the CDN asks for the session.
fn run_direct(app: tauri::AppHandle, id: String, spec: ResumeSpec, retry_label: Option<String>) {
    tauri::async_runtime::spawn(async move {
        // The previous task on the same file (just paused) finishes right away.
        let mut gave_up = true;
        for _ in 0..150 {
            if !direct_running().lock().unwrap().contains(&id) {
                gave_up = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if gave_up {
            tracing::warn!(target: "download", "run_direct({}): previous one did not finish in 30s, aborting the new one", id);
            return;
        }
        // After a restart, the app state may not be ready yet.
        for _ in 0..75 {
            if app.try_state::<crate::AppState>().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let target = PathBuf::from(spec.target());
        let url = match &spec {
            ResumeSpec::Flightsim { url, .. } | ResumeSpec::HosterFile { url, .. } => url.clone(),
        };
        let res = fetch_direct_to_file(url.clone(), target.clone(), app.clone(), DirectSink::Job { id: id.clone() }).await;
        let cancelled = |e: &str| external_cancels().lock().unwrap().remove(&id) || e == CANCELLED;
        match (spec, res) {
            (_, Err(e)) if e == PAUSED => {}
            (ResumeSpec::Flightsim { src_url, .. }, Ok(_)) => {
                finish_flightsim_file(&app, &target, src_url.as_deref(), Some(&id), true)
            }
            (ResumeSpec::HosterFile { label, password, .. }, Ok(server_name)) => {
                let path = match server_name {
                    Some(name) => rename_to_server_name(&target, &name),
                    None => target.clone(),
                };
                let fixed = fix_archive_extension(&path);
                hoster_job(&app, &label, HosterStatus::Downloaded);
                let _ = app.emit(
                    "embedded-download://finished",
                    serde_json::json!({ "path": fixed.to_string_lossy(), "window": label, "password": password }),
                );
            }
            (_, Err(e)) if cancelled(&e) => {
                let _ = std::fs::remove_file(&target);
                external_job(&app, &id, HosterStatus::Cancelled);
            }
            (ResumeSpec::Flightsim { .. }, Err(e)) if e.starts_with(AUTH_FALLBACK) => {
                // It asks for the session: it is retried in the window (if still open).
                tracing::warn!(target: "livery", "the CDN asked for the session ({e}) → retrying in the window");
                let _ = std::fs::remove_file(&target);
                flightsim_webview_only().lock().unwrap().insert(url.clone());
                external_job(&app, &id, HosterStatus::Failed(crate::tr!("livery.downloadFailed")));
                if let (Some(w), Ok(parsed)) = (retry_label.and_then(|l| app.get_webview(&l)), url.parse::<tauri::Url>()) {
                    let _ = w.navigate(parsed);
                }
            }
            (_, Err(e)) => {
                // What was downloaded stays: "Retry" continues from there.
                tracing::warn!(target: "livery", "direct download failed: {e}");
                let msg = match e.strip_prefix(PAGE_ERROR) {
                    Some(said) => crate::tr!("livery.hostSaid", msg = said),
                    None => crate::tr!("livery.downloadFailedRetry"),
                };
                external_job(&app, &id, HosterStatus::Failed(msg));
            }
        }
    });
}

// (25/10) In-progress BROWSER (WebView2) downloads, per job: they can be
// paused and resumed from the panel while SimFleet stays open. They live on
// the UI thread, like their events.
#[cfg(target_os = "windows")]
thread_local! {
    static WEBVIEW_OPS: std::cell::RefCell<HashMap<String, webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation>> =
        std::cell::RefCell::new(HashMap::new());
}

/// (25/10) Browser downloads paused by the user: their "failed" (the
/// interruption) is not a failure.
fn webview_paused() -> &'static Mutex<HashSet<String>> {
    static P: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn set_job_pausable(app: &tauri::AppHandle, id: &str, pausable: bool) {
    let Some(state) = app.try_state::<crate::AppState>() else { return };
    let downloads = state.downloads.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        downloads.set_pausable(&id, pausable).await;
    });
}

#[cfg(target_os = "windows")]
fn track_webview_op(
    app: &tauri::AppHandle,
    id: &str,
    op: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
) {
    WEBVIEW_OPS.with(|m| m.borrow_mut().insert(id.to_string(), op.clone()));
    set_job_pausable(app, id, true);
}

/// The operation finished (or was canceled / failed beyond remedy): it stops being
/// pausable. A user pause keeps it.
#[cfg(target_os = "windows")]
fn webview_op_state_changed(
    app: &tauri::AppHandle,
    id: &str,
    op: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON, COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED,
        COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
    };
    let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
    // SAFETY: called from its COM event, on the UI thread.
    unsafe {
        let _ = op.State(&mut state);
        let gone = if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
            true
        } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
            let mut reason = COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
            let _ = op.InterruptReason(&mut reason);
            reason != COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED
                && !webview_paused().lock().unwrap().contains(id)
                && {
                    let mut can = windows_core::BOOL::default();
                    let _ = op.CanResume(&mut can);
                    !can.as_bool()
                }
        } else {
            false
        };
        if gone {
            WEBVIEW_OPS.with(|m| m.borrow_mut().remove(id));
            webview_paused().lock().unwrap().remove(id);
            set_job_pausable(app, id, false);
        }
    }
}

/// (25/10) Pauses or resumes the browser download of job `id`. `false`
/// if there is no live one (it already finished, or was lost on restarting SimFleet).
pub(crate) async fn set_webview_download_paused(app: &tauri::AppHandle, id: &str, pause: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
        let key = id.to_string();
        if pause {
            webview_paused().lock().unwrap().insert(key.clone());
        }
        let posted = app.run_on_main_thread(move || {
            let ok = WEBVIEW_OPS.with(|m| {
                m.borrow().get(&key).is_some_and(|op| {
                    // SAFETY: WebView2 COM on the UI thread.
                    unsafe { if pause { op.Pause() } else { op.Resume() } }.is_ok()
                })
            });
            let _ = tx.send(ok);
        });
        let ok = posted.is_ok() && rx.await.unwrap_or(false);
        if !pause || !ok {
            webview_paused().lock().unwrap().remove(id);
        }
        ok
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, id, pause);
        false
    }
}

/// (25/10) Prefix of the `fetch_direct_to_file` error when the server
/// responded with a page instead of the file; the page's text follows.
const PAGE_ERROR: &str = "PAGE:";

/// (25/10) Visible text of an error page (no scripts or styles), on
/// one line and at most 300 characters.
fn page_text(html: &str) -> String {
    let doc = scraper::Html::parse_document(html);
    let body = scraper::Selector::parse("body").unwrap();
    let skip = scraper::Selector::parse("script, style, noscript").unwrap();
    let hidden: HashSet<_> = doc.select(&skip).flat_map(|e| e.descendants().map(|n| n.id())).collect();
    let text: String = doc
        .select(&body)
        .next()
        .map(|b| {
            b.descendants()
                .filter(|n| !hidden.contains(&n.id()))
                .filter_map(|n| n.value().as_text().map(|t| t.to_string()))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = line.chars().take(300).collect();
    if out.is_empty() {
        out = crate::tr!("livery.hostNoText");
    }
    out
}

/// (v7) Fixes the extension of a downloaded file according to its MAGIC BYTES
/// (the content signature), not the URL. Hosters serve the file
/// from endpoints without a real name (modsfire: `d.php?p=<base64>`), so
/// `download_filename` saves it as `d.php.zip` even if the content is a
/// `.rar` → the installer tries to open a rar as zip and fails ("Could not
/// find EOCD"). We read the signature and rename to the correct extension. If the
/// signature isn't a known archive (or the rename fails), it is left as is.
fn fix_archive_extension(path: &Path) -> PathBuf {
    use std::io::Read;
    let mut buf = [0u8; 8];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    if read < 4 {
        return path.to_path_buf();
    }
    let cur = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // (v8.3) An installer the server already named as such is left alone: a
    // .msix/.appx starts with "PK" but must NOT be extracted as .zip.
    if matches!(cur.as_str(), "exe" | "msi" | "msix" | "msixbundle" | "appx") {
        return path.to_path_buf();
    }
    let ext = if buf.starts_with(b"PK") {
        "zip"
    } else if buf.starts_with(b"Rar!") {
        "rar"
    } else if buf.starts_with(&[0x37, 0x7A, 0xBC, 0xAF]) {
        "7z"
    } else if buf.starts_with(b"MZ") {
        // (v8.3) Executable (installer / loose app) served without a real name
        // (`d.php.zip`): the installer treats it as .exe (goes to a folder).
        "exe"
    } else if buf.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        "msi"
    } else {
        return path.to_path_buf(); // unknown signature → leave it alone
    };
    if cur == ext {
        return path.to_path_buf();
    }
    let new_path = path.with_extension(ext);
    match std::fs::rename(path, &new_path) {
        Ok(()) => {
            tracing::info!(
                target: "hoster",
                "extension corrected by signature: {} → {}",
                path.display(), new_path.display()
            );
            new_path
        }
        Err(e) => {
            tracing::warn!(target: "hoster", "could not rename {}: {e}", path.display());
            path.to_path_buf()
        }
    }
}

/// (v7) Joins the parts of a multi-volume file (Skybound "Part 1/2/…") and
/// returns the path ready to install. `files` comes in download order
/// (part 1..N). Detects the type by the signature of part 1:
///   · **RAR5** (ALL parts start with `Rar!`): it is a volume set.
///     Renames to `simfleet-addon.partN.rar` — on extracting part 1, `unrar`
///     finds and joins the siblings in the same directory on its own.
///   · **rest** (byte-split 7z/zip `.001/.002`, or old RAR): concatenates the
///     parts IN ORDER into a single file with the correct extension.
/// With a single part, it fixes the extension by signature (same as single-file).
fn join_parts(files: &[PathBuf], dir: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind, Read};
    if files.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, "no parts"));
    }
    if files.len() == 1 {
        return Ok(fix_archive_extension(&files[0]));
    }
    // Signature (first 8 bytes) of each part.
    let mut sigs: Vec<[u8; 8]> = Vec::with_capacity(files.len());
    for f in files {
        let mut buf = [0u8; 8];
        let n = std::fs::File::open(f)
            .and_then(|mut fh| fh.read(&mut buf))
            .unwrap_or(0);
        if n < 4 {
            return Err(Error::new(ErrorKind::InvalidData, "empty/unreadable part"));
        }
        sigs.push(buf);
    }
    let is_rar = |s: &[u8; 8]| s.starts_with(b"Rar!");

    // Case 1: RAR5 volume set (all parts signed `Rar!`).
    if is_rar(&sigs[0]) && sigs.iter().all(is_rar) {
        let mut first = None;
        for (k, f) in files.iter().enumerate() {
            let target = dir.join(format!("simfleet-addon.part{}.rar", k + 1));
            std::fs::rename(f, &target)?;
            if k == 0 {
                first = Some(target);
            }
        }
        let first = first.unwrap();
        tracing::info!(
            target: "hoster",
            "multi-part RAR: {} volumes → {}", files.len(), first.display()
        );
        return Ok(first);
    }

    // Case 2: byte-split (7z/zip `.001/.002`, or old RAR) → concatenate in order.
    let ext = if is_rar(&sigs[0]) {
        "rar"
    } else if sigs[0].starts_with(&[0x37, 0x7A, 0xBC, 0xAF]) {
        "7z"
    } else if sigs[0].starts_with(b"PK") {
        "zip"
    } else {
        "bin"
    };
    let out = dir.join(format!("simfleet-addon.{ext}"));
    {
        let mut w = std::fs::File::create(&out)?;
        for f in files {
            let mut r = std::fs::File::open(f)?;
            std::io::copy(&mut r, &mut w)?;
        }
    }
    // Deletes the raw parts already concatenated.
    for f in files {
        let _ = std::fs::remove_file(f);
    }
    tracing::info!(
        target: "hoster",
        "multi-part concatenated: {} parts → {}", files.len(), out.display()
    );
    if ext == "bin" {
        // Unknown signature → tries to fix by the result's bytes.
        return Ok(fix_archive_extension(&out));
    }
    Ok(out)
}

/// (v7) Is the resolved URL a DIRECT (presigned) link to a CDN, which
/// we can download over HTTP without browser cookies? Hosters (modsfire)
/// redirect their `d.php` to a presigned Cloudflare R2 URL
/// (`…r2.cloudflarestorage.com/…?X-Amz-Signature=…`). Those download much more
/// reliably with `reqwest` (resumes + retries) than with WebView2's downloader,
/// which hangs on large files (reported bug: it cut off at ~1.5 GB).
/// The `get.php` flow of SceneryAddons/Simplaza does NOT match here → it still goes through
/// WebView2 (works for their smaller files).
fn is_direct_download_url(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("x-amz-signature=") || u.contains("r2.cloudflarestorage.com")
}

/// (v8.3) What is needed to launch a download via `reqwest` from the hoster
/// window (presigned R2 URL). NOTE: the VaultDrop CDN does NOT work here —
/// its link (`cdn.vaultdrop.workers.dev/dl/<token>`) is only accepted by the
/// browser that requested it (410 to reqwest, verified live) → WebView2.
#[derive(Clone)]
struct DirectCtx {
    app: tauri::AppHandle,
    label: String,
    dir: PathBuf,
    files: Arc<Mutex<Vec<PathBuf>>>,
    idx: Arc<Mutex<usize>>,
    urls: Vec<String>,
    password: Option<String>,
    webview_only: Arc<Mutex<HashSet<String>>>,
}

impl DirectCtx {
    /// Downloads `url` to `target` in the background and on finishing advances to the
    /// next part or sends it to install. `use_server_name`: renames the
    /// file to the `Content-Disposition` name (single part only; parts
    /// keep their sequential name so they can be joined).
    fn spawn(
        &self,
        url: String,
        target: PathBuf,
        part_label: String,
        use_server_name: bool,
    ) {
        let ctx = self.clone();
        // (25/10) A single file: pausable and resumable (also after
        // restarting). Multi-part ones still have no pause.
        if use_server_name {
            remember_resume(
                &ctx.app,
                ctx.label.strip_prefix("hoster-dl-").unwrap_or(&ctx.label),
                &ResumeSpec::HosterFile {
                    url: url.clone(),
                    target: target.to_string_lossy().into_owned(),
                    label: ctx.label.clone(),
                    password: ctx.password.clone(),
                },
            );
        }
        tauri::async_runtime::spawn(async move {
            let result = fetch_direct_to_file(
                url.clone(),
                target.clone(),
                ctx.app.clone(),
                DirectSink::Hoster { win_label: ctx.label.clone(), part_label },
            )
            .await;
            match result {
                // Paused from Downloads: what was downloaded stays; run_direct resumes it.
                Err(e) if e == PAUSED => {}
                Ok(server_name) => {
                    let target = match server_name.filter(|_| use_server_name) {
                        Some(name) => rename_to_server_name(&target, &name),
                        None => target,
                    };
                    advance_after_part(
                        target, &ctx.files, &ctx.idx, &ctx.urls, &ctx.dir, &ctx.app, &ctx.label,
                        ctx.password.as_deref(),
                    );
                }
                // The link asks for the browser session (cookies) → let
                // WebView2 download it: it is marked and requested again from the window.
                Err(e) if e.starts_with(AUTH_FALLBACK) => {
                    tracing::warn!(
                        target: "hoster",
                        "direct download rejected ({e}) → retrying in the WebView"
                    );
                    ctx.webview_only.lock().unwrap().insert(url.clone());
                    let _ = std::fs::remove_file(&target);
                    if let (Some(w), Ok(u)) =
                        (ctx.app.get_webview_window(&ctx.label), url.parse::<tauri::Url>())
                    {
                        let _ = w.navigate(u);
                    }
                }
                // (25/10) The server sent a page (limit, expired link…)
                // instead of the file: what it says is shown.
                Err(e) if e.starts_with(PAGE_ERROR) => {
                    let said = e[PAGE_ERROR.len()..].to_string();
                    tracing::warn!(target: "hoster", "the host responded with a page, not the file: {said}");
                    let _ = std::fs::remove_file(&target);
                    show_hoster_failure(&ctx.app, &ctx.label, &crate::tr!("livery.hostSaid", msg = said));
                }
                Err(e) => {
                    tracing::error!(target: "hoster", "direct download failed: {e}");
                    show_hoster_failure(&ctx.app, &ctx.label, &crate::tr!("livery.downloadFailedConn"));
                }
            }
        });
    }
}

/// (25/10) VaultDrop's final link (`cdn.vaultdrop.workers.dev/dl/<token>`).
/// It only delivers to its own browser (410 to anyone else) and is single-use,
/// so the window always downloads it.
fn is_vaultdrop_cdn(url: &tauri::Url) -> bool {
    url.host_str().is_some_and(|h| h.ends_with("vaultdrop.workers.dev")) && url.path().starts_with("/dl/")
}

/// (v8.3) File name from a `Content-Disposition`
/// (`attachment; filename="x.7z"; filename*=UTF-8''x%20y.7z`). `filename*`
/// (RFC 5987) takes priority.
fn content_disposition_filename(value: &str) -> Option<String> {
    let parts: Vec<&str> = value.split(';').map(str::trim).collect();
    let param = |name: &str| {
        parts.iter().find_map(|p| {
            let (k, v) = p.split_once('=')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    if let Some(ext) = param("filename*") {
        let raw = ext.splitn(3, '\'').nth(2).unwrap_or(&ext).to_string();
        if let Ok(decoded) = urlencoding::decode(&raw) {
            if !decoded.trim().is_empty() {
                return Some(decoded.into_owned());
            }
        }
    }
    param("filename").filter(|n| !n.trim().is_empty())
}

/// Renames the download to the name the server gave (sanitized). If it
/// can't be done, it stays as it was (the extension is fixed later by the signature).
fn rename_to_server_name(target: &Path, server_name: &str) -> PathBuf {
    let clean: String = server_name
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .filter(|c| !c.is_control())
        .collect();
    let clean = clean.trim().trim_end_matches('.');
    if clean.is_empty() {
        return target.to_path_buf();
    }
    let new_path = target.with_file_name(clean);
    if new_path == target {
        return new_path;
    }
    match std::fs::rename(target, &new_path) {
        Ok(()) => new_path,
        Err(e) => {
            tracing::warn!(target: "hoster", "could not rename to {clean}: {e}");
            target.to_path_buf()
        }
    }
}

/// (v7) Advances the flow after completing ONE part (whether from reqwest or
/// WebView2): saves the file, and either navigates to the next part (the hoster
/// re-resolves its URL) or joins them all and sends to install. Works the same for
/// the single-part case (`urls.len()==1` → joins 1 file → installs).
fn advance_after_part(
    target: PathBuf,
    files: &Arc<Mutex<Vec<PathBuf>>>,
    idx: &Arc<Mutex<usize>>,
    urls: &[String],
    dir: &Path,
    app: &tauri::AppHandle,
    win_label: &str,
    password: Option<&str>,
) {
    files.lock().unwrap().push(target);
    let done = {
        let mut i = idx.lock().unwrap();
        *i += 1;
        *i
    };
    if done < urls.len() {
        tracing::info!(target: "hoster", "part {}/{} ready — moving on to the next", done, urls.len());
        // (v8.3) The window was hidden: it comes back for the next part (on
        // VaultDrop you have to press Download again).
        let part = crate::tr!("livery.partOf", i = done + 1, total = urls.len());
        hoster_job(app, win_label, HosterStatus::Waiting(Some(part)));
        if let Some(w) = app.get_webview_window(win_label) {
            let _ = w.eval(
                "window.__sfDownloading=false;window.__sfPart='';\
                 if(window.__sfSet)window.__sfSet('off');",
            );
            if let Ok(u) = urls[done].parse::<tauri::Url>() {
                let _ = w.navigate(u);
            }
            let _ = w.show();
            let _ = w.set_focus();
        }
    } else {
        let files_v = files.lock().unwrap().clone();
        match join_parts(&files_v, dir) {
            Ok(out) => {
                // (v7) Everything downloaded → we show "processing files…" in the overlay
                // (the WebView covers SimFleet) and send to install with the password.
                if let Some(w) = app.get_webview_window(win_label) {
                    let _ = w.eval("if(window.__sfProcessing)window.__sfProcessing();");
                }
                hoster_job(app, win_label, HosterStatus::Downloaded);
                let _ = app.emit(
                    "embedded-download://finished",
                    serde_json::json!({
                        "path": out.to_string_lossy(),
                        "window": win_label,
                        "password": password,
                    }),
                );
            }
            Err(e) => {
                // We do NOT install a fragment: joining failed → we notify and do NOT emit
                // `finished` (otherwise the installer would take part 1 as the
                // complete addon).
                tracing::error!(target: "hoster", "could not join {} parts: {e}", files_v.len());
                show_hoster_failure(
                    app, win_label,
                    &crate::tr!("livery.joinPartsFailed"),
                );
            }
        }
    }
}

/// (v7) Shows a terminal failure in the hoster overlay: unblocks, stops the
/// driver's auto-advance and leaves the message + Cancel button.
fn show_hoster_failure(app: &tauri::AppHandle, win_label: &str, msg: &str) {
    hoster_job(app, win_label, HosterStatus::Failed(msg.to_string()));
    if let Some(w) = app.get_webview_window(win_label) {
        let js = format!(
            "window.__sfStop=true;window.__sfDownloading=false;\
             if(window.__sfSet)window.__sfSet('hint',{msg:?});"
        );
        let _ = w.eval(&js);
        // (v8.3) It was hidden while downloading: let the failure be seen.
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// (v8.3) Temporary folder of a hoster window (one per download). The
/// manager deletes it when canceling from the Downloads panel.
pub(crate) fn hoster_dl_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(MIRROR_DL_DIR).join(label)
}

/// (v8.3) Reports to the Downloads job (`hoster-dl-<job>`) what happens in its
/// hoster window, which is hidden while it downloads.
fn hoster_job(app: &tauri::AppHandle, win_label: &str, status: HosterStatus) {
    let Some(id) = win_label.strip_prefix("hoster-dl-") else { return };
    let Some(state) = app.try_state::<crate::AppState>() else { return };
    let downloads = state.downloads.clone();
    let id = id.to_string();
    tauri::async_runtime::spawn(async move {
        downloads.hoster_status(&id, status).await;
    });
}

/// (v7) Downloads a DIRECT (presigned) URL to a file with `reqwest`, with
/// **resume** (HTTP Range) and **retries**, pushing real progress to the
/// overlay. It is the reliable downloader for large hoster files (WebView2's
/// hangs). Aborts if the window was closed (cancel). `part_label`
/// is shown as "part X of N". (v8.3) Returns the file name from the
/// `Content-Disposition`, if there was one, and reports progress to the Downloads panel.
/// (25/10) Whom a direct download notifies of progress and what cancels it.
#[derive(Clone)]
enum DirectSink {
    /// Hoster window: progress in its overlay and in its job; closing the
    /// window cancels.
    Hoster { win_label: String, part_label: String },
    /// flightsim.to livery: progress in its Downloads job; only the
    /// panel's button cancels it (the window can be closed).
    Job { id: String },
}

impl DirectSink {
    /// Downloads job id.
    fn id(&self) -> &str {
        match self {
            DirectSink::Hoster { win_label, .. } => win_label.strip_prefix("hoster-dl-").unwrap_or(win_label),
            DirectSink::Job { id } => id,
        }
    }

    /// (25/10) Do we have to stop? `PAUSED` (what was downloaded stays) or `CANCELLED`.
    fn stop(&self, app: &tauri::AppHandle) -> Option<&'static str> {
        if direct_pauses().lock().unwrap().contains(self.id()) {
            return Some(PAUSED);
        }
        let cancelled = match self {
            DirectSink::Hoster { win_label, .. } => app.get_webview_window(win_label).is_none(),
            DirectSink::Job { id } => external_cancels().lock().unwrap().contains(id),
        };
        cancelled.then_some(CANCELLED)
    }

    fn overlay(&self, app: &tauri::AppHandle, pct: f64, bps: f64, eta: &str) {
        if let DirectSink::Hoster { win_label, part_label } = self {
            if let Some(w) = app.get_webview_window(win_label) {
                let js = format!(
                    "window.__sfPart={part_label:?};window.__sfProgress&&window.__sfProgress({pct:.1},'{}','{}')",
                    fmt_speed(bps),
                    eta
                );
                let _ = w.eval(&js);
            }
        }
    }

    fn job(&self, app: &tauri::AppHandle, done: u64, total: u64, bps: u64) {
        match self {
            DirectSink::Hoster { win_label, part_label } => hoster_job(
                app,
                win_label,
                HosterStatus::Progress { done, total, bps, part: (!part_label.is_empty()).then(|| part_label.clone()) },
            ),
            DirectSink::Job { id } => external_job(app, id, HosterStatus::Progress { done, total, bps, part: None }),
        }
    }
}

async fn fetch_direct_to_file(
    url: String,
    target: PathBuf,
    app: tauri::AppHandle,
    sink: DirectSink,
) -> Result<Option<String>, String> {
    use futures_util::StreamExt;
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;
    const MAX_ATTEMPTS: u32 = 4;
    // No data for this span → we treat it as a stall: retry (resume) and
    // also check whether the user closed the window. Key to NOT hanging when the
    // CDN accepts the connection but stops sending bytes (live socket, no EOF).
    const STALL_SECS: u64 = 25;
    // (25/10) While it lasts, no other download is launched on this file.
    let _running = RunGuard::new(sink.id());

    let client = reqwest::Client::builder()
        .user_agent(CHROME_UA)
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let mut last_err = String::new();
    let mut server_name: Option<String> = None;
    for attempt in 1..=MAX_ATTEMPTS {
        // Canceled (window closed / panel button) before (re)starting.
        if let Some(why) = sink.stop(&app) {
            return Err(why.into());
        }
        // Resumes from what was already downloaded (if something was left from a previous attempt).
        let have = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        let mut req = client.get(&url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        // Bounded send(): if the server accepts the connection but never sends
        // headers, we don't hang forever.
        let resp = match tokio::time::timeout(Duration::from_secs(45), req.send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                last_err = crate::tr!("dl.direct.connection", e = e);
                tokio::time::sleep(Duration::from_millis(800)).await;
                continue;
            }
            Err(_) => {
                last_err = crate::tr!("dl.direct.timeout");
                continue;
            }
        };
        let status = resp.status();
        tracing::info!(
            target: "hoster",
            "direct download: HTTP {} · {} · {} bytes (attempt {attempt})",
            status,
            resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|h| h.to_str().ok()).unwrap_or("-"),
            resp.content_length().map_or("?".to_string(), |l| l.to_string())
        );
        if !status.is_success() {
            // (v8.3) Rejected upfront, with nothing downloaded: the link may
            // need the browser cookies → the caller passes it to the WebView.
            // (25/10) 410 upfront: the CDN only serves its own browser.
            if matches!(status.as_u16(), 401 | 403 | 410) && attempt == 1 && have == 0 {
                return Err(format!("{AUTH_FALLBACK}{status}"));
            }
            // 403/410 → the presigned link expired (retrying is useless).
            if matches!(status.as_u16(), 403 | 410) {
                return Err(crate::tr!("dl.direct.linkExpired", status = status));
            }
            last_err = format!("HTTP {status}");
            tokio::time::sleep(Duration::from_millis(800)).await;
            continue;
        }
        if server_name.is_none() {
            server_name = resp
                .headers()
                .get(reqwest::header::CONTENT_DISPOSITION)
                .and_then(|h| h.to_str().ok())
                .and_then(content_disposition_filename);
        }
        // (25/10) A page instead of the file (limit, expired link…):
        // its text is returned to show it to the user.
        let is_html = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
        if is_html && have == 0 {
            let body = resp.text().await.unwrap_or_default();
            return Err(format!("{PAGE_ERROR}{}", page_text(&body)));
        }
        let resuming = status.as_u16() == 206;
        let base = if resuming { have } else { 0 };
        let total = resp.content_length().map(|l| base + l).unwrap_or(0);

        // (25/10) The folder may have disappeared between a pause and its resume.
        if let Some(parent) = target.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let file = if resuming && have > 0 {
            tokio::fs::OpenOptions::new().append(true).open(&target).await
        } else {
            tokio::fs::File::create(&target).await
        };
        let mut file = file.map_err(|e| crate::tr!("dl.direct.file", e = e))?;

        let mut downloaded = base;
        let mut last_job = std::time::Instant::now();
        let mut last_bytes = downloaded;
        let mut last_t = std::time::Instant::now();
        let mut stream = resp.bytes_stream();
        let mut mid_fail = false;
        loop {
            // Each chunk with a time cap: if nothing arrives within STALL_SECS, it is either
            // a stall (retry/resume) or the user canceled (window closed).
            let chunk = match tokio::time::timeout(Duration::from_secs(STALL_SECS), stream.next()).await {
                Err(_) => {
                    if let Some(why) = sink.stop(&app) {
                        return Err(why.into());
                    }
                    last_err = format!("no data for {STALL_SECS}s (stall)");
                    mid_fail = true;
                    break;
                }
                Ok(None) => break, // EOF
                Ok(Some(Ok(c))) => c,
                Ok(Some(Err(e))) => {
                    last_err = format!("stream: {e}");
                    mid_fail = true;
                    break;
                }
            };
            if let Err(e) = file.write_all(&chunk).await {
                return Err(format!("escritura: {e}"));
            }
            downloaded += chunk.len() as u64;
            let now = std::time::Instant::now();
            let dt = now.duration_since(last_t).as_secs_f64();
            if dt >= 0.3 {
                // Did the user cancel? → abort cleanly.
                if let Some(why) = sink.stop(&app) {
                    return Err(why.into());
                }
                let bps = (downloaded - last_bytes) as f64 / dt;
                last_bytes = downloaded;
                last_t = now;
                let pct = if total > 0 {
                    (downloaded as f64 / total as f64) * 100.0
                } else {
                    -1.0
                };
                let eta = if total > 0 && downloaded <= total && bps > 1.0 {
                    fmt_eta((total - downloaded) as f64 / bps)
                } else {
                    String::new()
                };
                sink.overlay(&app, pct, bps, &eta);
                if last_job.elapsed().as_secs_f64() >= 1.0 {
                    last_job = std::time::Instant::now();
                    sink.job(&app, downloaded, total, bps as u64);
                }
            }
        }
        let _ = file.flush().await;

        // Success only if it did NOT cut off midway, downloaded SOMETHING, and (if we know the total)
        // reached the total. That way an empty/truncated 200 is NOT taken as complete.
        let magic_ok = if total == 0 && downloaded > 4 {
            // No Content-Length → verify the file starts with a known magic.
            let mut buf = [0u8; 4];
            if let Ok(mut f) = tokio::fs::File::open(&target).await {
                use tokio::io::AsyncReadExt;
                let _ = f.read_exact(&mut buf).await;
            }
            matches!(&buf, b"PK\x03\x04" | b"Rar!" | [0x37, 0x7A, 0xBC, 0xAF])
                || buf[..2] == [0x1F, 0x8B] // gzip
                || target.extension().and_then(|e| e.to_str()).is_some_and(|e| !matches!(e, "zip" | "rar" | "7z" | "gz"))
        } else {
            true
        };
        if !mid_fail && downloaded > 0 && (total == 0 || downloaded >= total) && magic_ok {
            tracing::info!(
                target: "hoster",
                "reqwest downloaded {} bytes → {} (attempt {})", downloaded, target.display(), attempt
            );
            return Ok(server_name);
        }
        // Cut off midway → retry (will resume from `downloaded`).
        tracing::warn!(
            target: "hoster",
            "direct download cut off ({downloaded} bytes) — retry {attempt}/{MAX_ATTEMPTS}: {last_err}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    }
    Err(crate::tr!("dl.direct.failedAfter", n = MAX_ATTEMPTS, e = last_err))
}

// ===========================================================================
// flightsim.to addon update tracking (v6.2.60)
// ===========================================================================

/// Checks for updates of the addons you downloaded from flightsim.to through the
/// embedded browser. Compares the catalog's current `updatedAt` against the
/// baseline saved on install. Returns one entry per tracked folder
/// (the front filters by `hasUpdate`).
#[tauri::command]
pub async fn flightsim_check_updates(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<crate::flightsim_track::FlightsimUpdate>, String> {
    Ok(crate::flightsim_track::check_updates(&state.db, &state.http).await)
}

/// Marks a flightsim.to addon as handled: advances its baseline to the
/// current `updatedAt` so the badge doesn't reappear after pressing it.
#[tauri::command]
pub async fn flightsim_ack_update(
    folder_name: String,
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    crate::flightsim_track::ack_update(&state.db, &state.http, &folder_name).await;
    Ok(())
}

/// (26/10) State of the flightsim.to account read (no network).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FstoAccountStatus {
    /// `None`: it has never been read yet.
    pub logged_in: Option<bool>,
    pub checked_at: Option<String>,
    pub updates: usize,
}

#[tauri::command]
pub async fn fsto_account_status(state: tauri::State<'_, crate::AppState>) -> Result<FstoAccountStatus, String> {
    let c = crate::fsto_account::cached(&state.db).await;
    Ok(FstoAccountStatus {
        logged_in: c.as_ref().map(|s| s.logged_in),
        checked_at: c.as_ref().and_then(|s| s.checked_at.clone()),
        updates: c.map_or(0, |s| s.items.len()),
    })
}

/// (26/10) Reads the account again now (e.g. after signing in).
#[tauri::command]
pub async fn fsto_account_refresh(app: tauri::AppHandle, state: tauri::State<'_, crate::AppState>) -> Result<FstoAccountStatus, String> {
    let s = crate::fsto_account::refresh(&app, &state.db).await?;
    Ok(FstoAccountStatus { logged_in: Some(s.logged_in), checked_at: s.checked_at, updates: s.items.len() })
}

/// (v6.2.74) 2020/2024 compatibility of an embedded download (by its temp
/// path → file_id → flightsim.to detail). None if that path did not come from a
/// download of the embedded one associated with a flightsim.to file.
#[tauri::command]
pub async fn flightsim_download_meta(
    path: String,
    state: tauri::State<'_, crate::AppState>,
) -> Result<Option<crate::flightsim_track::FlightsimMeta>, String> {
    let file_id = state
        .livery_downloads
        .lock()
        .ok()
        .and_then(|m| m.get(&path).cloned());
    let Some(file_id) = file_id else {
        return Ok(None);
    };
    Ok(crate::flightsim_track::fetch_meta(&state.http, &file_id).await)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod download_name_tests {
    use super::*;

    /// (25/10) Only VaultDrop's final link (to read its error page).
    #[test]
    fn the_vaultdrop_cdn_link_is_recognised() {
        let cdn: tauri::Url = "https://cdn.vaultdrop.workers.dev/dl/VYmIr192iOuwUcDL57sePP".parse().unwrap();
        let share: tauri::Url = "https://vaultdrop.st/s/wtyj4gBsrl".parse().unwrap();
        let other: tauri::Url = "https://cdn.vaultdrop.workers.dev/assets/app.js".parse().unwrap();
        assert!(is_vaultdrop_cdn(&cdn));
        assert!(!is_vaultdrop_cdn(&share) && !is_vaultdrop_cdn(&other));
    }

    /// (25/10) Of an error page only its visible text remains.
    #[test]
    fn an_error_page_is_read_as_its_visible_text() {
        let html = r#"<html><head><style>.a{color:red}</style><script>var x=1;</script></head>
            <body><h1>Download limit reached</h1><p>Try again   in 2 hours.</p><noscript>enable js</noscript></body></html>"#;
        assert_eq!(page_text(html), "Download limit reached Try again in 2 hours.");
        assert_eq!(page_text("<html><body><script>1</script></body></html>"), crate::tr!("livery.hostNoText"));
    }

    #[test]
    fn server_suggested_name_wins_when_it_has_a_known_extension() {
        let url: tauri::Url = "https://vaultdrop.st/api/share/dl/abc123".parse().unwrap();
        assert_eq!(
            pick_download_name(Some("fenix-navdata-aerohub.7z"), &url),
            "fenix-navdata-aerohub.7z"
        );
        // No known extension (e.g. only the Downloads folder) → the URL's.
        assert_eq!(pick_download_name(Some("Downloads"), &url), "abc123.zip");
        assert_eq!(pick_download_name(None, &url), "abc123.zip");
    }

    #[test]
    fn signatures_fix_the_extension_but_never_touch_named_installers() {
        let tmp = tempfile::tempdir().unwrap();
        let exe_as_zip = tmp.path().join("d.php.zip");
        std::fs::write(&exe_as_zip, b"MZ\x90\x00\x03\x00\x00\x00").unwrap();
        assert_eq!(fix_archive_extension(&exe_as_zip), tmp.path().join("d.php.exe"));

        let msix = tmp.path().join("App.msix");
        std::fs::write(&msix, b"PK\x03\x04rest").unwrap();
        assert_eq!(fix_archive_extension(&msix), msix);

        let rar_as_zip = tmp.path().join("pack.zip");
        std::fs::write(&rar_as_zip, b"Rar!\x1a\x07\x01\x00").unwrap();
        assert_eq!(fix_archive_extension(&rar_as_zip), tmp.path().join("pack.rar"));
    }

    #[test]
    fn vaultdrop_cdn_stays_in_the_webview() {
        // Its link is only accepted by the browser that requested it (410 to reqwest).
        assert!(!is_direct_download_url("https://cdn.vaultdrop.workers.dev/dl/abc"));
        assert!(is_direct_download_url("https://x.r2.cloudflarestorage.com/f?X-Amz-Signature=1"));
    }

    #[test]
    fn content_disposition_names() {
        assert_eq!(
            content_disposition_filename(r#"attachment; filename="rex-new-heavy.7z""#).as_deref(),
            Some("rex-new-heavy.7z")
        );
        assert_eq!(
            content_disposition_filename("attachment; filename=plain.zip; filename*=UTF-8''con%20espacio.zip")
                .as_deref(),
            Some("con espacio.zip")
        );
        assert_eq!(content_disposition_filename("inline"), None);
    }
}
