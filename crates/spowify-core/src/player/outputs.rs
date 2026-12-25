//! Lists the sound outputs that Soloist can play through.

/// A sound output of the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutput {
    /// What Soloist's `--audio-device` takes.
    pub id: String,
    pub name: String,
}

/// Returns the outputs that are plugged in. Empty on systems other than Windows. Blocks the thread.
pub fn audio_outputs() -> Vec<AudioOutput> {
    #[cfg(windows)]
    {
        windows_outputs().unwrap_or_else(|error| {
            tracing::warn!(%error, "could not list the sound outputs");
            Vec::new()
        })
    }
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(windows)]
fn windows_outputs() -> windows::core::Result<Vec<AudioOutput>> {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    // SAFETY: COM is initialised on this thread, and uninitialised only if that succeeded, after
    // `list` has dropped its interfaces.
    unsafe {
        let started = CoInitializeEx(None, COINIT_MULTITHREADED);
        let outputs = list();
        if started.is_ok() {
            CoUninitialize();
        }
        outputs
    }
}

/// Reads the active outputs.
///
/// # Safety
///
/// COM must be initialised on this thread.
#[cfg(windows)]
unsafe fn list() -> windows::core::Result<Vec<AudioOutput>> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};

    // SAFETY: the caller initialised COM. The ID is copied before its memory is freed.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut outputs = Vec::new();
        for index in 0..devices.GetCount()? {
            let device = devices.Item(index)?;
            let id = device.GetId()?;
            let text = id.to_string();
            CoTaskMemFree(Some(id.0.cast()));
            let properties = device.OpenPropertyStore(STGM_READ)?;
            let name = properties.GetValue(&PKEY_Device_FriendlyName)?.to_string();
            if let Ok(id) = text {
                outputs.push(AudioOutput { id, name });
            }
        }
        Ok(outputs)
    }
}
