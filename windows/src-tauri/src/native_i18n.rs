//! Texto nativo (bandeja del sistema y notificaciones) en español, inglés y chino.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeLang {
  Es,
  En,
  ZhCn,
  ZhTw,
}

impl NativeLang {
  pub fn from_pref(raw: &str) -> Self {
    match raw.trim() {
      "es-ES" => Self::Es,
      "zh-TW" => Self::ZhTw,
      "zh-CN" => Self::ZhCn,
      _ => Self::En,
    }
  }

  pub fn is_valid_pref(raw: &str) -> bool {
    matches!(raw, "es-ES" | "en-US" | "zh-CN" | "zh-TW" | "ko-KR" | "ru-RU" | "vi-VN" | "id-ID")
  }

  fn pick(self, es: &'static str, en: &'static str, zh_cn: &'static str, zh_tw: &'static str) -> &'static str {
    match self {
      Self::Es => es,
      Self::En => en,
      Self::ZhCn => zh_cn,
      Self::ZhTw => zh_tw,
    }
  }

  pub fn tray_toggle(self) -> &'static str {
    self.pick("Mostrar / ocultar SiteSwitcher", "Show / Hide SiteSwitcher", "显示 / 隐藏 SiteSwitcher", "顯示 / 隱藏 SiteSwitcher")
  }

  pub fn tray_check_update(self) -> &'static str {
    self.pick("Buscar actualizaciones…", "Check for Updates…", "检查更新…", "檢查更新…")
  }

  pub fn tray_quit(self) -> &'static str {
    self.pick("Salir de SiteSwitcher", "Quit SiteSwitcher", "退出 SiteSwitcher", "結束 SiteSwitcher")
  }

  pub fn test_notification(self) -> (&'static str, &'static str) {
    (
      self.pick("Notificación de prueba de SiteSwitcher", "SiteSwitcher test notification", "SiteSwitcher 测试通知", "SiteSwitcher 測試通知"),
      self.pick(
        "Las notificaciones de escritorio funcionan.",
        "Desktop notifications are working.",
        "桌面通知已正常工作。",
        "桌面通知已正常工作。",
      ),
    )
  }
}
