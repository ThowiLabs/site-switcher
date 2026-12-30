// SiteSwitcher: puente generico de descargas (blob/data/https) para cualquier sitio.
(function () {
  if (window.__siteAndroidBridgeInit) return;
  window.__siteAndroidBridgeInit = true;
  function postBridge(payload) {
    try {
      if (window.SiteAndroidBridge && typeof window.SiteAndroidBridge.postMessage === "function") {
        window.SiteAndroidBridge.postMessage(JSON.stringify(payload));
        return true;
      }
    } catch (_) {}
    return false;
  }
  if (!window.__siteBlobRegistry) {
    const registry = new Map();
    window.__siteBlobRegistry = registry;
    try {
      const origCreate = URL.createObjectURL.bind(URL);
      const origRevoke = URL.revokeObjectURL.bind(URL);
      URL.createObjectURL = function (obj) {
        const u = origCreate(obj);
        try {
          if (typeof Blob !== "undefined" && obj instanceof Blob) {
            registry.set(u, obj);
            while (registry.size > 16) {
              const oldest = registry.keys().next().value;
              if (!oldest) break;
              registry.delete(oldest);
            }
          }
        } catch (_) {}
        return u;
      };
      URL.revokeObjectURL = function (u) {
        if (registry.has(u)) {
          setTimeout(() => {
            registry.delete(u);
            try { origRevoke(u); } catch (_) {}
          }, 60000);
          return;
        }
        return origRevoke(u);
      };
    } catch (_) {}
  }

  function requestNativeDownload(url, fileName, mimeType) {
    if (!url || typeof url !== "string") return false;
    if (postBridge({ type: "download_request", url: url, fileName: fileName || "", mimeType: mimeType || "" })) {
      return true;
    }
    if (window.SiteAndroid && typeof window.SiteAndroid.reportDownloadRequest === "function") {
      try {
        window.SiteAndroid.reportDownloadRequest(url, fileName || "", mimeType || "");
        return true;
      } catch (_) {}
    }
    return false;
  }

  function maybeInterceptAnchorDownload(anchor) {
    if (!anchor || anchor.tagName !== "A") return false;
    const rawHref = anchor.href || anchor.getAttribute("href") || "";
    if (!rawHref) return false;
    const dlName = (anchor.getAttribute("download") || anchor.download || "").trim();
    if (rawHref.startsWith("blob:")) {
      return requestNativeDownload(rawHref, dlName, "");
    }
    if (rawHref.startsWith("data:")) {
      // Respect SiteJsBridge's 700,000-char WebMessage cap so oversized data: URLs fall back cleanly
      if (rawHref.length > 680000) return false;
      return requestNativeDownload(rawHref, dlName, "");
    }
    if (anchor.hasAttribute("download") && rawHref.startsWith("https://")) {
      return requestNativeDownload(rawHref, dlName, "");
    }
    return false;
  }

  // Intercept both programmatic `a.click()` and user-clicked `<a download>` links so blob:/data:
  // document downloads (e.g. .ovpn, .txt, .js) preserve exact filenames and never get silently dropped.
  if (!window.__siteAnchorDownloadHooked) {
    window.__siteAnchorDownloadHooked = true;
    try {
      const origAnchorClick = HTMLAnchorElement.prototype.click;
      HTMLAnchorElement.prototype.click = function () {
        try {
          if (maybeInterceptAnchorDownload(this)) return;
        } catch (_) {}
        return origAnchorClick.apply(this, arguments);
      };
    } catch (_) {}
    try {
      document.addEventListener("click", function (ev) {
        try {
          const target = ev.target && ev.target.closest ? ev.target.closest("a[href]") : null;
          if (target && maybeInterceptAnchorDownload(target)) {
            ev.preventDefault();
            ev.stopPropagation();
          }
        } catch (_) {}
      }, true);
    } catch (_) {}
  }

  window.__siteExportBlobDownload = async function (transferId, url, suggestedName, mimeType) {
    const sendChunk = (chunk) => {
      if (postBridge({ type: "download_chunk", transferId: transferId, chunk: chunk })) return;
      if (window.SiteAndroid && typeof window.SiteAndroid.reportDownloadChunk === "function") {
        window.SiteAndroid.reportDownloadChunk(transferId, chunk);
      }
    };
    const sendEnd = (name, mime) => {
      if (postBridge({ type: "download_end", transferId: transferId, fileName: name || "", mimeType: mime || "" })) return;
      if (window.SiteAndroid && typeof window.SiteAndroid.reportDownloadEnd === "function") {
        window.SiteAndroid.reportDownloadEnd(transferId, name || "", mime || "");
      }
    };
    const sendError = (msg) => {
      if (postBridge({ type: "download_error", transferId: transferId, message: String(msg || "unknown") })) return;
      if (window.SiteAndroid && typeof window.SiteAndroid.reportDownloadError === "function") {
        window.SiteAndroid.reportDownloadError(transferId, String(msg || "unknown"));
      }
    };

    try {
      let blob = window.__siteBlobRegistry && window.__siteBlobRegistry.get(url);
      if (!blob) {
        const res = await fetch(url);
        if (!res.ok) throw new Error("HTTP " + res.status);
        blob = await res.blob();
      }
      const CHUNK_SIZE = 384 * 1024;
      const total = blob.size || 0;
      for (let offset = 0; offset < total; offset += CHUNK_SIZE) {
        const slice = blob.slice(offset, Math.min(offset + CHUNK_SIZE, total));
        const b64 = await new Promise((resolve, reject) => {
          const reader = new FileReader();
          const timer = setTimeout(() => {
            try { reader.abort(); } catch (_) {}
            reject(new Error("FileReader timeout"));
          }, 30000);
          reader.onload = () => {
            clearTimeout(timer);
            const out = String(reader.result || "");
            const idx = out.indexOf(",");
            resolve(idx >= 0 ? out.slice(idx + 1) : out);
          };
          reader.onabort = () => {
            clearTimeout(timer);
            reject(new Error("FileReader aborted"));
          };
          reader.onerror = () => {
            clearTimeout(timer);
            reject(reader.error || new Error("FileReader error"));
          };
          reader.readAsDataURL(slice);
        });
        if (b64) sendChunk(b64);
      }
      sendEnd(suggestedName || "", (blob && blob.type) || mimeType || "");
    } catch (err) {
      sendError(err && err.message ? err.message : String(err));
    }
  };

})();
