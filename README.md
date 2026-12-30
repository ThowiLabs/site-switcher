# SiteSwitcher

Gestor de múltiples cuentas para cualquier sitio web. Cada cuenta vive en su
propio contenedor aislado (cookies, sesión y almacenamiento separados), así
puedes tener varias cuentas del mismo sitio abiertas y cambiar entre ellas
al instante, sin cerrar sesión.

Fork de propósito general de
[lucaisgrowing/muse-switcher](https://github.com/lucaisgrowing/muse-switcher)
(MIT), sin nada específico de Muse: solo cuentas, sitios, respaldo y ajustes.

## Plataformas

- **Windows** (Tauri/WebView2) — instalador NSIS
- **Linux** (Tauri/WebKitGTK) — paquete `.deb`
- **Android** (Kotlin/Compose, perfiles WebView) — APK

No hay versión macOS en este fork. Los identificadores son propios
(`org.siteswitcher.app` / `org.siteswitcher.android`), así que convive con
la app original sin reemplazarla ni compartir datos.

## Qué hace

- **Sitios configurables**: nombre, URL de inicio, dominios permitidos para
  login/popups (OAuth/SSO), color y User-Agent. Presets: GitHub, ChatGPT,
  Claude, Gemini, X, Reddit, Gmail y WhatsApp Web.
- **Cuentas por sitio**, cada una con contenedor aislado, proxy propio
  (HTTP/HTTPS/SOCKS5, con relay autenticado en escritorio), zona horaria,
  etiquetas, fijadas y búsqueda.
- **Importar/exportar cookies** (Netscape, JSON o cabecera) por cuenta:
  útil cuando un sitio bloquea el login dentro de un webview.
- **Respaldo cifrado** (AES-256-GCM) de sitios, cuentas y cookies, local o
  vía WebDAV, compatible entre escritorio y Android.
- Pantalla dividida, mini ventana, bandeja del sistema, descargas,
  precarga de cuentas y PIN de privacidad (escritorio).
- **Idioma español** (también inglés y chino; Android además coreano, ruso
  e indonesio heredados).

## Qué no hace

Sin group chat, skills/plugins, cuotas/usage, quick prompts, pipeline,
spaces, handoff, relay móvil, MCP gateway, proxy de código ni
auto-aprobación. Solo gestionar cuentas.

## Limitaciones conocidas

- Algunos sitios bloquean el inicio de sesión en webviews (p. ej. OAuth de
  Google con `disallowed_useragent`), y passkeys/WebAuthn o DRM Widevine
  pueden no funcionar. Plan B: importa las cookies de tu navegador.
- En Android el proxy es global al proceso: se aplica el de la cuenta
  activa al cambiar de cuenta.
- El actualizador apunta a un repo placeholder
  (`ThowiLabs/site-switcher`).

## Compilar

Requisitos: Node 20+, Rust estable, y en Linux las librerías de
WebKitGTK/GTK de Tauri. Android: JDK 21, Android SDK 35, Gradle 8.10.

```bash
npm install
npm run typecheck
npm run build:linux     # .deb
npm run build:win       # instalador NSIS (en Windows o compilación cruzada con cargo-xwin)
cd android && gradle assembleDebug
```

## Licencia

MIT. Ver `LICENSE` (copyright de los autores originales de muse-switcher).
