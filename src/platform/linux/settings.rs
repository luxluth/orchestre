use zbus::{OwnedVariant, proxy};

use crate::platform::{ColorScheme, HeaderLayout};

#[proxy(
    interface = "org.freedesktop.portal.Settings",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
pub trait Settings {
    fn read_one(&self, namespace: &str, key: &str) -> zbus::Result<OwnedVariant>;

    #[zbus(signal)]
    fn setting_changed(&self, namespace: &str, key: &str, value: OwnedVariant);
}

pub fn parse_color_scheme(val: OwnedVariant) -> Option<ColorScheme> {
    match u32::try_from(val).ok()? {
        1 => Some(ColorScheme::Dark),
        2 => Some(ColorScheme::Light),
        _ => Some(ColorScheme::NoPreference),
    }
}

pub fn parse_button_layout(val: OwnedVariant) -> Option<HeaderLayout> {
    if let Ok(s) = String::try_from(val) {
        Some(HeaderLayout::from_portal_layout(&s))
    } else {
        None
    }
}
