//! my-mail on Windows' taskbar (`docs/DESIGN.md` §3.45): whose windows are ours, and what the icon's menu has under "Tasks".
//! **Not tried yet**: it compiles, and never ran.

// The shell's objects are COM.
#![allow(unsafe_code)]

use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
    SetCurrentProcessExplicitAppUserModelID, ShellLink,
};
use windows::core::{Error, HSTRING, Interface as _};

/// Has the taskbar take this program for the one of the Start menu's shortcut, which has the same `id`: before there is a window.
///
/// # Errors
///
/// What Windows says.
pub fn name_program(id: &str) -> Result<(), Error> {
    let id = HSTRING::from(id);
    // SAFETY: a text that ends in a zero, read during the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(&id) }
}

/// Writes the tasks of the program with this `id`: what each is called, and the option this program is started with for it. On a
/// thread of its own: Windows writes a file.
///
/// # Errors
///
/// What Windows says; the menu is as before.
pub fn set_tasks(id: &str, tasks: &[(&str, &str)]) -> Result<(), Error> {
    // SAFETY: once on this thread, and taken back below when it succeeded. Shell links are single-threaded.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
    let written = write(id, tasks);
    // SAFETY: it belongs to the call above, and every object made since is gone.
    unsafe { CoUninitialize() };
    written
}

fn write(id: &str, tasks: &[(&str, &str)]) -> Result<(), Error> {
    let program = HSTRING::from(std::env::current_exe().map_err(Error::from)?.as_os_str());
    // SAFETY: COM runs on this thread, every text ends in a zero and is read during its call, and the pointers are to what lives
    // longer than the call.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        list.SetAppID(&HSTRING::from(id))?;
        let mut slots = 0;
        // What the user took out of the menu: only of the kinds that he can.
        let _: IObjectArray = list.BeginList(&raw mut slots)?;
        let lines: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for (title, option) in tasks {
            let line: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            line.SetPath(&program)?;
            line.SetArguments(&HSTRING::from(*option))?;
            line.SetIconLocation(&program, 0)?;
            let store: IPropertyStore = line.cast()?;
            let (key, value) = (PKEY_Title, PROPVARIANT::from(*title));
            store.SetValue(&raw const key, &raw const value)?;
            store.Commit()?;
            lines.AddObject(&line)?;
        }
        list.AddUserTasks(&lines)?;
        list.CommitList()
    }
}
