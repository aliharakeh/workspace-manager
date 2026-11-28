//! Standard handles for the console modes of a GUI-subsystem executable.

/// Makes stdin/stdout/stderr usable. Handles inherited from the parent (pipes,
/// files) are left alone. A missing one is connected to the parent's console
/// when it has one; otherwise it stays closed (writes fail quietly).
#[cfg(all(windows, not(debug_assertions)))]
pub fn attach() {
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };
    use windows::core::w;

    let missing = |which| match unsafe { GetStdHandle(which) } {
        Ok(h) => h.is_invalid() || h.0.is_null(),
        Err(_) => true,
    };
    let slots = [
        (STD_INPUT_HANDLE, w!("CONIN$"), GENERIC_READ.0),
        (STD_OUTPUT_HANDLE, w!("CONOUT$"), GENERIC_WRITE.0),
        (STD_ERROR_HANDLE, w!("CONOUT$"), GENERIC_WRITE.0),
    ];
    if !slots.iter().any(|(which, _, _)| missing(*which)) {
        return;
    }
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    for (which, name, access) in slots {
        if !missing(which) {
            continue;
        }
        let handle: Result<HANDLE, _> = unsafe {
            CreateFileW(
                name,
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        if let Ok(h) = handle {
            let _ = unsafe { SetStdHandle(which, h) };
        }
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
pub fn attach() {}
