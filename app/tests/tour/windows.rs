//! UI Automation, which Windows' screen readers use.
#![allow(unsafe_code)] // COM has no other way.

use std::path::Path;
use std::process::Command;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    TreeScope_Children, TreeScope_Descendants, UIA_InvokePatternId, UIA_ProcessIdPropertyId,
};
use windows::core::Result;

pub(super) struct Hands {
    automation: IUIAutomation,
    process: i32,
}

impl Hands {
    /// For the windows of this process.
    pub(super) fn on(process: u32) -> Self {
        // SAFETY: this thread is the test's own and keeps COM until it ends; the class is Windows' own.
        let automation = unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        Self {
            automation,
            process: process.try_into().unwrap(),
        }
    }

    /// Everything that shows in the app's windows and has a name. Something may go while it is looked at: the next look
    /// tells.
    fn look(&self) -> Result<Vec<(String, IUIAutomationElement)>> {
        let mut seen = self.everything()?;
        seen.retain(|(name, _)| !name.is_empty());
        Ok(seen)
    }

    /// The same, with what has no name.
    pub(super) fn everything(&self) -> Result<Vec<(String, IUIAutomationElement)>> {
        let mut seen = Vec::new();
        // SAFETY: calls to objects that these variables hold.
        unsafe {
            let ours = self
                .automation
                .CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(self.process))?;
            let all = self.automation.CreateTrueCondition()?;
            let root = self.automation.GetRootElement()?;
            let windows = root.FindAll(TreeScope_Children, &ours)?;
            for window in 0..windows.Length()? {
                let inside = windows
                    .GetElement(window)?
                    .FindAll(TreeScope_Descendants, &all)?;
                for number in 0..inside.Length()? {
                    let element = inside.GetElement(number)?;
                    let (Ok(name), Ok(hidden)) =
                        (element.CurrentName(), element.CurrentIsOffscreen())
                    else {
                        continue;
                    };
                    if !hidden.as_bool() {
                        seen.push((name.display().to_string(), element));
                    }
                }
            }
        }
        Ok(seen)
    }

    /// The first window of the app, as Windows knows it.
    pub(super) fn window(&self) -> Result<HWND> {
        // SAFETY: as above.
        unsafe {
            let ours = self
                .automation
                .CreatePropertyCondition(UIA_ProcessIdPropertyId, &VARIANT::from(self.process))?;
            let root = self.automation.GetRootElement()?;
            root.FindFirst(TreeScope_Children, &ours)?
                .CurrentNativeWindowHandle()
        }
    }

    pub(super) fn names(&self) -> Vec<String> {
        let seen = self.look().unwrap_or_default();
        seen.into_iter().map(|(name, _)| name).collect()
    }

    /// Presses what is called `wanted`, or else what has it in its name. `false` when nothing like it can be pressed.
    pub(super) fn press(&self, wanted: &str) -> bool {
        let seen = self.look().unwrap_or_default();
        let whole = seen.iter().filter(|(name, _)| name == wanted);
        let part = seen
            .iter()
            .filter(|(name, _)| name != wanted && name.contains(wanted));
        whole.chain(part).any(|(_, element)| {
            // SAFETY: as above.
            unsafe {
                element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|button| button.Invoke())
                    .is_ok()
            }
        })
    }

    /// The browser is closed, as whoever has signed in does: Windows lets no program push itself in front of another.
    #[allow(clippy::unused_self)] // macOS asks the app itself.
    pub(super) fn come_to_the_front(&self) {
        let _ = Command::new("taskkill")
            .args([
                "/f",
                "/im",
                "msedge.exe",
                "/im",
                "chrome.exe",
                "/im",
                "firefox.exe",
            ])
            .output();
    }
}

/// What takes a picture of the whole screen: .NET, by the `PowerShell` that every Windows has.
pub(super) fn picture(file: &Path) -> Command {
    let mut command = Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(
            "$ErrorActionPreference = 'Stop'; \
             Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
             $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
             $picture = New-Object System.Drawing.Bitmap $screen.Width, $screen.Height; \
             $pen = [System.Drawing.Graphics]::FromImage($picture); \
             $pen.CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size); \
             $picture.Save($env:MY_MAIL_PICTURE, [System.Drawing.Imaging.ImageFormat]::Png)",
        )
        .env("MY_MAIL_PICTURE", file);
    command
}
