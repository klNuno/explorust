use super::log;
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows_core::{PCWSTR, Result, implement};

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Sink {
    hwnd: isize,
    volume_msg: u32,
    output_msg: u32,
}

impl Sink {
    fn post(&self, msg: u32, wp: usize) {
        // SAFETY: posts a value-only message to the bar from the audio thread.
        let _ = unsafe { PostMessageW(Some(HWND(self.hwnd as _)), msg, WPARAM(wp), LPARAM(0)) };
    }
}

impl IAudioEndpointVolumeCallback_Impl for Sink_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.post(self.volume_msg, super::status::STATUS_AUDIO);
        Ok(())
    }
}

impl IMMNotificationClient_Impl for Sink_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.post(self.output_msg, 0);
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> { Ok(()) }
}

pub(super) struct Audio {
    devices: IMMDeviceEnumerator,
    notifications: Option<IMMNotificationClient>,
    sink: IAudioEndpointVolumeCallback,
    endpoint: Option<IAudioEndpointVolume>,
}

impl Audio {
    pub fn new(hwnd: HWND, volume_msg: u32, output_msg: u32) -> Result<Self> {
        use windows_core::Interface;
        // SAFETY: audio COM interfaces used on the bar's initialized STA.
        let devices: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
        let sink: IAudioEndpointVolumeCallback = Sink { hwnd: hwnd.0 as isize, volume_msg, output_msg }.into();
        let notifications: IMMNotificationClient = sink.cast()?;
        // SAFETY: the registered notification reference is held until Drop.
        let registered = unsafe { devices.RegisterEndpointNotificationCallback(&notifications) }.is_ok();
        let mut audio = Self { devices, notifications: registered.then_some(notifications), sink, endpoint: None };
        audio.rebind();
        Ok(audio)
    }

    pub fn rebind(&mut self) {
        // SAFETY: all interface calls use the bar's STA. A missing output is normal.
        unsafe {
            let endpoint = self.devices.GetDefaultAudioEndpoint(eRender, eConsole)
                .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None));
            if let Some(old) = self.endpoint.take() {
                let _ = old.UnregisterControlChangeNotify(&self.sink);
            }
            if let Ok(endpoint) = endpoint {
                let _ = endpoint.RegisterControlChangeNotify(&self.sink);
                self.endpoint = Some(endpoint);
            }
        }
    }

    pub fn read(&self) -> Option<(f32, bool)> {
        let endpoint = self.endpoint.as_ref()?;
        // SAFETY: calls on the bar's STA against an owned interface.
        unsafe { Some((endpoint.GetMasterVolumeLevelScalar().ok()?, endpoint.GetMute().ok()?.as_bool())) }
    }

    pub fn step(&self, notches: i32) {
        let Some(endpoint) = &self.endpoint else {
            log::line(&format!("volume wheel: {notches} steps, no default output"));
            return;
        };
        // SAFETY: the bar owns the endpoint interface, and a null event context is supported.
        unsafe {
            let Ok(level) = endpoint.GetMasterVolumeLevelScalar() else { return };
            let next = crate::volume::adjust(level, notches);
            if next != level && let Err(error) = endpoint.SetMasterVolumeLevelScalar(next, std::ptr::null()) {
                log::line(&format!("volume wheel: {error}"));
            }
        }
    }
}

impl Audio {
    /// A volume key, as Windows steps it: the endpoint's own step (2 %) and a mute toggle.
    pub fn key(&self, key: crate::appcommand::Volume) {
        use crate::appcommand::Volume;
        let Some(endpoint) = &self.endpoint else {
            log::line(&format!("volume key {key:?}: no default output"));
            return;
        };
        // SAFETY: the bar owns the endpoint interface, and a null event context is supported.
        let done = unsafe {
            match key {
                Volume::Up => endpoint.VolumeStepUp(std::ptr::null()),
                Volume::Down => endpoint.VolumeStepDown(std::ptr::null()),
                Volume::Mute => endpoint.GetMute().and_then(|m| endpoint.SetMute(!m.as_bool(), std::ptr::null())),
            }
        };
        if let Err(e) = done {
            log::line(&format!("volume key {key:?}: {e}"));
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: unregisters callbacks on the same thread that registered them.
        unsafe {
            if let Some(notifications) = &self.notifications {
                let _ = self.devices.UnregisterEndpointNotificationCallback(notifications);
            }
            if let Some(endpoint) = &self.endpoint {
                let _ = endpoint.UnregisterControlChangeNotify(&self.sink);
            }
        }
    }
}
