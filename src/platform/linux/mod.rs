use futures_util::StreamExt;
use mtk::windowing::WindowHandle;
use tokio::runtime::Builder;

use super::PlatformMessage;

mod pw;
mod settings;

use settings::SettingsProxy;

pub fn spawn<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    pw::spawn_pipewire(handle.clone());

    eprintln!("[platform]: Using linux platform. _Yoshinoya_");
    std::thread::Builder::new()
        .name("orchplatform".to_string())
        .spawn(move || {
            let rt = Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("failed to build tokio runtime");

            if let Err(e) = rt.block_on(watch_settings(handle)) {
                eprintln!("[platform]: linux platform exited with error: {e}");
            }
        })
        .unwrap();
}

async fn watch_settings<M>(handle: WindowHandle<M>) -> zbus::Result<()>
where
    M: From<PlatformMessage> + Send + 'static,
{
    let send = |msg: PlatformMessage| {
        let _ = handle.send(M::from(msg));
    };

    let conn = zbus::Connection::session().await?;
    let settings_proxy = SettingsProxy::new(&conn).await?;
    let mut settings_changes = settings_proxy.receive_setting_changed().await?;

    if let Ok(val) = settings_proxy
        .read_one("org.freedesktop.appearance", "color-scheme")
        .await
        && let Some(scheme) = settings::parse_color_scheme(val)
    {
        send(PlatformMessage::ColorSchemeChanged(scheme));
    }

    if let Ok(val) = settings_proxy
        .read_one("org.gnome.desktop.wm.preferences", "button-layout")
        .await
        && let Some(layout) = settings::parse_button_layout(val)
    {
        send(PlatformMessage::ButtonLayoutChanged(layout));
    }

    while let Some(signal) = settings_changes.next().await {
        if let Ok(args) = signal.args() {
            match (args.namespace, args.key) {
                ("org.freedesktop.appearance", "color-scheme") => {
                    if let Some(scheme) = settings::parse_color_scheme(args.value) {
                        send(PlatformMessage::ColorSchemeChanged(scheme));
                    }
                }
                ("org.gnome.desktop.wm.preferences", "button-layout") => {
                    if let Some(layout) = settings::parse_button_layout(args.value) {
                        send(PlatformMessage::ButtonLayoutChanged(layout));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
