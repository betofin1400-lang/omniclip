use omniclip_shared::{
    models::{ContentType, OmniItem},
    paths,
};
use std::sync::mpsc;
use tracing::info;

pub struct ClipboardMonitor {
    interval_ms: u64,
    capture_images: bool,
}

impl ClipboardMonitor {
    pub fn new(config: &omniclip_shared::config::AppConfig) -> Self {
        Self {
            interval_ms: config.clipboard.capture_interval_ms.max(100),
            capture_images: config.clipboard.capture_images,
        }
    }

    pub fn spawn_monitor(&self) -> Result<mpsc::Receiver<OmniItem>, String> {
        let (tx, rx) = mpsc::channel::<OmniItem>();
        let interval = self.interval_ms;
        let capture_images = self.capture_images;

        std::thread::spawn(move || {
            info!("Clipboard monitor started (interval {interval}ms, images={capture_images})");
            Self::watch_clipboard(tx, interval, capture_images);
        });

        Ok(rx)
    }

    fn watch_clipboard(tx: mpsc::Sender<OmniItem>, interval_ms: u64, capture_images: bool) {
        let mut last_text = String::new();
        let mut last_image_sig = String::new();

        loop {
            std::thread::sleep(std::time::Duration::from_millis(interval_ms));

            // Si el origen marca el clipboard como secreto (gestores de
            // contraseñas tipo Bitwarden, KeePassXC, 1Password, Secret Service),
            // saltarnos por completo esta iteración para no persistirlo.
            if Self::is_sensitive_clipboard() {
                continue;
            }

            // Check for text
            if let Ok(text) = Self::get_clipboard_text() {
                let trimmed = text.trim().to_string();
                if !trimmed.is_empty() && trimmed != last_text {
                    last_text = trimmed.clone();
                    let item = OmniItem::new_clipboard(trimmed, ContentType::PlainText);
                    if tx.send(item.clone()).is_err() {
                        info!("Channel closed, stopping text watcher");
                        break;
                    }
                    info!("Captured text: {} chars", item.content.len());
                }
            }

            // Check for image
            if !capture_images {
                continue;
            }
            if let Some(img_sig) = Self::get_image_signature() {
                if img_sig != last_image_sig && !img_sig.is_empty() {
                    last_image_sig = img_sig.clone();
                    if let Some(img_path) = Self::capture_image() {
                        let content = format!("[image] {}", img_path.display());
                        let mut item = OmniItem::new_clipboard(content, ContentType::Image);
                        item.file_path = Some(img_path.to_string_lossy().to_string());
                        if tx.send(item).is_err() {
                            return;
                        }
                        info!("Captured image: {}", img_path.display());
                    }
                }
            }
        }
    }

    /// Detecta si el clipboard actual está marcado como sensible. Los gestores
    /// de contraseñas anuncian MIME types especiales para que los clipboard
    /// managers los ignoren. Conocidos:
    ///   - `x-kde-passwordManagerHint`             (KDE / Bitwarden / KeePassXC)
    ///   - `org.kde.plasma.clipboard.secret`        (Plasma)
    ///   - `application/x-confidential`             (genérico)
    ///   - `text/x-password`                         (algunos)
    fn is_sensitive_clipboard() -> bool {
        let Ok(output) = std::process::Command::new("wl-paste")
            .args(["--list-types"])
            .output()
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let types = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        const SENSITIVE: &[&str] = &[
            "x-kde-passwordmanagerhint",
            "org.kde.plasma.clipboard.secret",
            "application/x-confidential",
            "text/x-password",
            "x-gnome-secret-clipboard",
        ];
        SENSITIVE.iter().any(|needle| types.contains(needle))
    }

    fn get_clipboard_text() -> Result<String, String> {
        // Pedir UTF-8 explícito; si el origen no lo ofrece, caer a text/plain.
        let try_fetch = |mime: &str| -> Option<Vec<u8>> {
            let output = std::process::Command::new("wl-paste")
                .args(["--type", mime])
                .output()
                .ok()?;
            if output.status.success() && !output.stdout.is_empty() {
                Some(output.stdout)
            } else {
                None
            }
        };

        let bytes = try_fetch("text/plain;charset=utf-8")
            .or_else(|| try_fetch("text/plain"))
            .or_else(|| try_fetch("UTF8_STRING"))
            .or_else(|| try_fetch("STRING"))
            .unwrap_or_default();

        // UTF-8 estricto; si falla, preservar todos los bytes como latin-1
        // (cada byte → codepoint). Evita que `from_utf8_lossy` los reemplace
        // por el replacement char U+FFFD que aparece como un glifo raro.
        match String::from_utf8(bytes) {
            Ok(s) => Ok(s),
            Err(e) => {
                let raw = e.into_bytes();
                Ok(raw.iter().map(|&b| b as char).collect())
            }
        }
    }

    fn get_image_signature() -> Option<String> {
        let output = std::process::Command::new("wl-paste")
            .args(["--type", "image/png"])
            .output()
            .ok()?;

        if output.status.success() && !output.stdout.is_empty() {
            Some(format!("{:x}", md5::compute(&output.stdout)))
        } else {
            None
        }
    }

    fn capture_image() -> Option<std::path::PathBuf> {
        let images_dir = paths::images_dir();
        let filename = format!(
            "img_{}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis()
        );
        let filepath = images_dir.join(&filename);

        let output = std::process::Command::new("wl-paste")
            .args(["--type", "image/png"])
            .output()
            .ok()?;

        if output.status.success() {
            omniclip_shared::paths::write_private(&filepath, &output.stdout).ok()?;
            Some(filepath)
        } else {
            None
        }
    }
}
