//! The audio output that Windows plays on by default. The player follows it by
//! itself: this only tells which one it is, and when it is gone.

use std::sync::mpsc;

use mtk::windowing::WindowHandle;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{PKEY_Device_EnumeratorName, PKEY_Device_FriendlyName},
        Foundation::PROPERTYKEY,
        Media::Audio::{
            DEVICE_STATE, DEVICE_STATE_ACTIVE, DigitalAudioDisplayDevice, EDataFlow, ERole,
            EndpointFormFactor, Headphones, Headset, IMMDevice, IMMDeviceEnumerator,
            IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, Speakers,
            eConsole, eRender,
        },
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ},
        UI::Shell::PropertiesSystem::IPropertyStore,
    },
    core::{BSTR, GUID, HSTRING, PCWSTR, Result, implement},
};

use crate::platform::{AudioOutput, OutputKind, PlatformMessage};

/// The windows crate has no such key: an `EndpointFormFactor`.
const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};

pub fn spawn<M>(handle: WindowHandle<M>)
where
    M: From<PlatformMessage> + Send + 'static,
{
    std::thread::Builder::new()
        .name("orchendpoint".to_string())
        .spawn(move || {
            super::init_com();
            if let Err(e) = watch(|message| {
                let _ = handle.send(M::from(message));
            }) {
                eprintln!("[platform/endpoint]: exited with error: {e}");
            }
        })
        .unwrap();
}

fn watch(send: impl Fn(PlatformMessage)) -> Result<()> {
    // SAFETY: COM is initialized on this thread.
    let devices: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let (changes, changed) = mpsc::channel();
    let client: IMMNotificationClient = Changes(changes).into();
    // SAFETY: the client outlives the loop below, which does not end while
    // it is registered.
    unsafe { devices.RegisterEndpointNotificationCallback(&client)? };

    let mut active: Option<String> = None;
    loop {
        if active.as_deref().is_some_and(|id| !is_there(&devices, id)) {
            active = None;
            send(PlatformMessage::OutputDisconnected);
        }
        // There may be none, or none any more.
        // SAFETY: plain COM calls on a live enumerator.
        let default = unsafe { devices.GetDefaultAudioEndpoint(eRender, eConsole) };
        if let Ok(output) = default.and_then(|device| describe(&device))
            && active.as_ref() != Some(&output.name)
        {
            active = Some(output.name.clone());
            send(PlatformMessage::OutputDeviceChanged(output));
        }

        if changed.recv().is_err() {
            return Ok(());
        }
        // One change comes as several.
        while changed.try_recv().is_ok() {}
    }
}

fn is_there(devices: &IMMDeviceEnumerator, id: &str) -> bool {
    // SAFETY: the string lives through the call, on a live enumerator.
    unsafe {
        devices
            .GetDevice(&HSTRING::from(id))
            .and_then(|device| device.GetState())
            .is_ok_and(|state| state == DEVICE_STATE_ACTIVE)
    }
}

fn describe(device: &IMMDevice) -> Result<AudioOutput> {
    // SAFETY: the id is a string of ours to free, read before that.
    let (name, properties) = unsafe {
        let id = device.GetId()?;
        let name = id.to_string();
        CoTaskMemFree(Some(id.as_ptr().cast()));
        (name?, device.OpenPropertyStore(STGM_READ)?)
    };
    let form = number(&properties, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR);
    let bus = text(&properties, &PKEY_Device_EnumeratorName).unwrap_or_default();
    Ok(AudioOutput {
        description: text(&properties, &PKEY_Device_FriendlyName).unwrap_or_else(|| name.clone()),
        kind: classify(&bus, form.map(|form| EndpointFormFactor(form as i32))),
        name,
    })
}

fn text(properties: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: the key lives through the call.
    let value = unsafe { properties.GetValue(key) }.ok()?;
    let text = BSTR::try_from(&value).ok()?;
    Some(String::from_utf16_lossy(&text))
}

fn number(properties: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    // SAFETY: the key lives through the call.
    let value = unsafe { properties.GetValue(key) }.ok()?;
    u32::try_from(&value).ok()
}

/// The kind of an output on `bus`, as Windows calls it, with this `form`.
#[allow(non_upper_case_globals)]
fn classify(bus: &str, form: Option<EndpointFormFactor>) -> OutputKind {
    if bus.starts_with("BTH") {
        return OutputKind::Bluetooth;
    }
    match form {
        Some(Speakers) => OutputKind::Speaker,
        Some(Headphones) => OutputKind::Headphones,
        Some(Headset) => OutputKind::Headset,
        Some(DigitalAudioDisplayDevice) => OutputKind::Hdmi,
        _ => OutputKind::Unknown,
    }
}

/// Tells that something changed, and not what: Windows calls it from threads
/// of its own, which must not wait on it.
#[implement(IMMNotificationClient)]
struct Changes(mpsc::Sender<()>);

impl IMMNotificationClient_Impl for Changes_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            let _ = self.0.send(());
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_has_the_kind_of_its_form_unless_it_is_bluetooth() {
        assert_eq!(classify("HDAUDIO", Some(Speakers)), OutputKind::Speaker);
        assert_eq!(classify("USB", Some(Headset)), OutputKind::Headset);
        assert_eq!(
            classify("HDAUDIO", Some(DigitalAudioDisplayDevice)),
            OutputKind::Hdmi
        );
        assert_eq!(classify("BTHENUM", Some(Headphones)), OutputKind::Bluetooth);
        assert_eq!(classify("", None), OutputKind::Unknown);
    }
}
