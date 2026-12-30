//! Scripts genericos inyectados en los contenedores de cuenta.

pub const BACKGROUND_RAF_INIT_JS: &str = r####"  (() => {
    try {
      if (window.__siteRafInstalled) return;
      window.__siteRafInstalled = true;
      const origRaf = window.requestAnimationFrame ? window.requestAnimationFrame.bind(window) : null;
      const origCancel = window.cancelAnimationFrame ? window.cancelAnimationFrame.bind(window) : null;
      if (!origRaf) return;
      let nextId = -1;
      const timers = new Map();
      window.requestAnimationFrame = (cb) => {
        if (typeof cb !== 'function') return 0;
        if (document.visibilityState === 'hidden' || window.__siteBgSuspended === true) {
          const id = nextId--;
          const tid = setTimeout(() => { timers.delete(id); cb(performance.now()); }, 32);
          timers.set(id, tid);
          return id;
        }
        return origRaf(cb);
      };
      window.cancelAnimationFrame = (id) => {
        if (timers.has(id)) {
          clearTimeout(timers.get(id));
          timers.delete(id);
          return;
        }
        if (origCancel) origCancel(id);
      };
    } catch (_) {}
  })();"####;

pub const BACKGROUND_SUSPEND_INIT_JS: &str = r####"  (() => {
    try {
      if (window !== window.top) return;
      if (window.__siteBgSuspendInstalled) return;
      window.__siteBgSuspendInstalled = true;
      window.__siteBgSuspended = false;

      const BG_NOISE_FETCH_RE = /google-analytics|googletagmanager|\/cdn-cgi\/rum|\/otlp\/|\/pixel\//i;

      if (typeof window.fetch === 'function') {
        const prevFetch = window.fetch.bind(window);
        window.fetch = function(input, init) {
          try {
            if (window.__siteBgSuspended) {
              const url = typeof input === 'string' ? input : (input && input.url ? String(input.url) : '');
              if (url && BG_NOISE_FETCH_RE.test(url)) {
                return Promise.resolve(new Response('{}', { status: 200, headers: { 'Content-Type': 'application/json' } }));
              }
            }
          } catch (_) {}
          return prevFetch(input, init);
        };
      }

      window.__siteSetBgSuspended = (suspend) => {
        const next = Boolean(suspend);
        if (next === window.__siteBgSuspended) return;
        window.__siteBgSuspended = next;
      };
    } catch (_) {}
  })();"####;


pub const FOREGROUND_RESUME_REFLOW_JS: &str = r####"  (() => {
    try {
      requestAnimationFrame(() => {
        try {
          document.dispatchEvent(new Event('visibilitychange'));
          window.dispatchEvent(new Event('focus'));
        } catch (_) {}
      });
    } catch (_) {}
  })();"####;

pub fn timezone_override_js(tz: &str) -> String {
  let tz_json = serde_json::to_string(tz).unwrap_or_else(|_| "\"\"".into());
  r####"    (() => {
      try {
        const tz = __TZ__;
        if (!tz) return;
        const OrigDTF = Intl.DateTimeFormat;
        const PatchedDTF = function(locales, options) {
          const nextOpts = Object.assign({}, options || {});
          if (!nextOpts.timeZone) nextOpts.timeZone = tz;
          return new OrigDTF(locales, nextOpts);
        };
        PatchedDTF.prototype = OrigDTF.prototype;
        PatchedDTF.supportedLocalesOf = OrigDTF.supportedLocalesOf;
        Intl.DateTimeFormat = PatchedDTF;
      } catch (_) {}
    })();"####.replace("__TZ__", &tz_json)
}


