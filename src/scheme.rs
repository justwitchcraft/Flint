//! Whether the desktop prefers dark or light colors.

use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// What the desktop said last. It is asked in the background, and tells when that changes.
pub struct Scheme(Arc<AtomicU8>);

const DARK: u8 = 1;
const LIGHT: u8 = 2;

impl Scheme {
    /// Asks for a new frame whenever the desktop changes its mind.
    pub fn watch(ctx: &egui::Context) -> Self {
        let scheme = Arc::new(AtomicU8::new(0));
        #[cfg(all(target_os = "linux", not(test)))]
        {
            let (heard, ctx) = (scheme.clone(), ctx.clone());
            let work = move || {
                // Without the portal, the colors just stay as they are.
                let _ = portal::listen(|value| {
                    heard.store(value, Ordering::Relaxed);
                    ctx.request_repaint();
                });
            };
            let _ = std::thread::Builder::new().name("scheme".into()).spawn(work);
        }
        let _ = ctx;
        Self(scheme)
    }

    /// `None` if the desktop has no preference.
    pub fn dark(&self, ctx: &egui::Context) -> Option<bool> {
        match self.0.load(Ordering::Relaxed) {
            DARK => Some(true),
            LIGHT => Some(false),
            _ => ctx.system_theme().map(|t| t == egui::Theme::Dark),
        }
    }
}

/// Desktops on Linux tell it through a portal, which the window itself does not ask.
#[cfg(all(target_os = "linux", not(test)))]
mod portal {
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedValue, Value};

    const PLACE: (&str, &str) = ("org.freedesktop.appearance", "color-scheme");

    /// Older portals put the value into another one.
    fn number(value: &Value) -> u8 {
        match value {
            Value::Value(inner) => number(inner),
            Value::U32(n) => u8::try_from(*n).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn listen(tell: impl Fn(u8)) -> zbus::Result<()> {
        let bus = Connection::session()?;
        let portal = Proxy::new(
            &bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )?;
        let place = [(0, PLACE.0), (1, PLACE.1)];
        let changes = portal.receive_signal_with_args("SettingChanged", &place)?;
        let ask = |method: &str| portal.call::<_, _, OwnedValue>(method, &PLACE);
        tell(number(&*ask("ReadOne").or_else(|_| ask("Read"))?));
        for change in changes {
            let (_, _, value): (String, String, OwnedValue) = change.body().deserialize()?;
            tell(number(&value));
        }
        Ok(())
    }
}
