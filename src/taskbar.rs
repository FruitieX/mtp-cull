//! Progress on the Windows taskbar button while files are copied.
//!
//! Other platforms have no equivalent here, so [`Taskbar::show`] is a no-op.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    None,
    Indeterminate,
    Normal(f32),
    Error(f32),
}

#[derive(Default)]
pub struct Taskbar {
    shown: Option<Progress>,
    #[cfg(windows)]
    native: Option<native::Native>,
    #[cfg(windows)]
    unavailable: bool,
}

impl Taskbar {
    /// Updates the taskbar button only when the visible state changes.
    pub fn show(&mut self, frame: &eframe::Frame, progress: Progress) {
        // Quantize so a running copy updates the shell at most ~500 times.
        let progress = match progress {
            Progress::Normal(value) => Progress::Normal((value.clamp(0.0, 1.0) * 500.0).round()),
            Progress::Error(value) => Progress::Error((value.clamp(0.0, 1.0) * 500.0).round()),
            other => other,
        };
        if self.shown == Some(progress) || (self.shown.is_none() && progress == Progress::None) {
            return;
        }
        self.shown = Some(progress);
        #[cfg(windows)]
        {
            if self.native.is_none() && !self.unavailable {
                self.native = native::Native::new(frame);
                self.unavailable = self.native.is_none();
            }
            if let Some(native) = &self.native {
                native.show(progress);
            }
        }
        #[cfg(not(windows))]
        let _ = frame;
    }
}

#[cfg(windows)]
mod native {
    use super::Progress;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TaskbarList,
    };

    pub struct Native {
        list: ITaskbarList3,
        window: HWND,
    }

    impl Native {
        pub fn new(frame: &eframe::Frame) -> Option<Self> {
            let RawWindowHandle::Win32(handle) = frame.window_handle().ok()?.as_raw() else {
                return None;
            };
            let window = HWND(handle.hwnd.get() as *mut core::ffi::c_void);
            // SAFETY: called on the UI thread that owns the window. Winit has
            // usually initialized COM already; repeating it is harmless.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let list: ITaskbarList3 =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok()?;
                list.HrInit().ok()?;
                Some(Self { list, window })
            }
        }

        pub fn show(&self, progress: Progress) {
            // SAFETY: valid interface and window handle owned by this process.
            // Failures only lose the taskbar decoration.
            unsafe {
                let _ = match progress {
                    Progress::None => self.list.SetProgressState(self.window, TBPF_NOPROGRESS),
                    Progress::Indeterminate => {
                        self.list.SetProgressState(self.window, TBPF_INDETERMINATE)
                    }
                    Progress::Normal(value) => self
                        .list
                        .SetProgressState(self.window, TBPF_NORMAL)
                        .and_then(|()| self.list.SetProgressValue(self.window, value as u64, 500)),
                    Progress::Error(value) => self
                        .list
                        .SetProgressState(self.window, TBPF_ERROR)
                        .and_then(|()| self.list.SetProgressValue(self.window, value as u64, 500)),
                };
            }
        }
    }
}
