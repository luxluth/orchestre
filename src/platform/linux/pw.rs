use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use mtk::windowing::WindowHandle;
use pipewire as pw;
use pw::metadata::{Metadata, MetadataListener};
use pw::types::ObjectType;

use crate::platform::{AudioOutput, OutputKind, PlatformMessage};

struct SinkInfo {
    name: String,
    description: String,
    kind: OutputKind,
}

struct PwState {
    sinks: HashMap<u32, SinkInfo>,
    default_sink_name: Option<String>,
    active_sink_id: Option<u32>,
    // Keep proxy and listener alive for the lifetime of the loop.
    _metadata: Option<(Metadata, MetadataListener)>,
}

fn classify_output(props: &pw::spa::utils::dict::DictRef) -> OutputKind {
    if props
        .get("node.name")
        .is_some_and(|n| n.starts_with("bluez_"))
    {
        return OutputKind::Bluetooth;
    }
    match props.get("device.form-factor") {
        Some("headphone") => return OutputKind::Headphones,
        Some("headset" | "hands-free") => return OutputKind::Headset,
        Some("speaker" | "internal") => return OutputKind::Speaker,
        _ => {}
    }
    match props.get("device.icon-name").unwrap_or_default() {
        s if s.contains("bluetooth") => OutputKind::Bluetooth,
        s if s.contains("headphone") => OutputKind::Headphones,
        s if s.contains("headset") => OutputKind::Headset,
        s if s.contains("hdmi") => OutputKind::Hdmi,
        s if s.contains("speaker") => OutputKind::Speaker,
        _ => OutputKind::Unknown,
    }
}

/// Extracts `"name"` from PipeWire's `{"name":"..."}` metadata JSON without pulling in serde_json.
fn extract_sink_name(json: &str) -> Option<String> {
    let after_key = json.split("\"name\"").nth(1)?;
    let after_colon = after_key.split(':').nth(1)?.trim_start();
    let inner = after_colon.strip_prefix('"')?;
    let end = inner.find('"')?;
    Some(inner[..end].to_string())
}

fn emit_active<M>(state: &mut PwState, handle: &WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    let Some(target) = state.default_sink_name.as_deref() else {
        return;
    };
    let Some((&id, sink)) = state.sinks.iter().find(|(_, s)| s.name == target) else {
        return;
    };
    if state.active_sink_id == Some(id) {
        return;
    }

    state.active_sink_id = Some(id);
    let _ = handle.send(M::from(PlatformMessage::OutputDeviceChanged(AudioOutput {
        name: sink.name.clone(),
        description: sink.description.clone(),
        kind: sink.kind.clone(),
    })));
}

pub fn spawn_pipewire<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    std::thread::Builder::new()
        .name("orchpw".to_string())
        .spawn(move || {
            pw::init();
            if let Err(e) = run_pw(handle) {
                eprintln!("[platform/pw]: exited with error: {e}");
            }
        })
        .unwrap();
}

fn run_pw<M>(handle: WindowHandle<M>) -> Result<(), pw::Error>
where
    M: From<PlatformMessage> + Send + 'static,
{
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let registry_ref = core.get_registry_rc()?;

    let state = Rc::new(RefCell::new(PwState {
        sinks: HashMap::new(),
        default_sink_name: None,
        active_sink_id: None,
        _metadata: None,
    }));

    let state_add = Rc::clone(&state);
    let handle_add = handle.clone();

    let state_rm = Rc::clone(&state);
    let handle_rm = handle.clone();

    let _listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else {
                return;
            };

            match global.type_ {
                ObjectType::Node if props.get("media.class") == Some("Audio/Sink") => {
                    let Some(name) = props.get("node.name") else {
                        return;
                    };

                    let description = props
                        .get("node.description")
                        .or_else(|| props.get("node.nick"))
                        .unwrap_or(name)
                        .to_string();

                    let mut st = state_add.borrow_mut();
                    st.sinks.insert(
                        global.id,
                        SinkInfo {
                            name: name.to_string(),
                            description,
                            kind: classify_output(props),
                        },
                    );
                    emit_active(&mut st, &handle_add);
                }
                ObjectType::Metadata if props.get("metadata.name") == Some("default") => {
                    let Ok(metadata) = registry_ref.bind::<Metadata, _>(global) else {
                        return;
                    };
                    let state_meta = Rc::clone(&state_add);
                    let handle_meta = handle_add.clone();

                    let meta_listener = metadata
                        .add_listener_local()
                        .property(move |_subject, key, _type, value| {
                            if key == Some("default.audio.sink") {
                                if let Some(name) = value.and_then(extract_sink_name) {
                                    let mut st = state_meta.borrow_mut();
                                    st.default_sink_name = Some(name);
                                    emit_active(&mut st, &handle_meta);
                                }
                            }
                            0
                        })
                        .register();

                    state_add.borrow_mut()._metadata = Some((metadata, meta_listener));
                }
                _ => {}
            }
        })
        .global_remove(move |id| {
            let mut st = state_rm.borrow_mut();
            st.sinks.remove(&id);
            if st.active_sink_id == Some(id) {
                st.active_sink_id = None;
                let _ = handle_rm.send(M::from(PlatformMessage::OutputDisconnected));
            }
        })
        .register();

    mainloop.run();

    Ok(())
}
