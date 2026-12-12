//! Which GPU renders the app. GPUI's DirectX backend takes the first adapter
//! DXGI enumerates, and Windows orders the adapters per executable from
//! `HKCU\Software\Microsoft\DirectX\UserGpuPreferences` (the key the Windows
//! "Graphics settings" page writes): the value name is the exe path, the data
//! `GpuPreference=<0|1|2>;` among other `key=value;` pairs. A change applies
//! the next time the app starts. Other platforms have no such switch.

/// The GPU preference for this executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuPreference {
    /// Windows decides (usually the power-saving GPU).
    #[default]
    Auto,
    /// The power-saving GPU (integrated).
    PowerSaving,
    /// The high-performance GPU (discrete).
    HighPerformance,
}

impl GpuPreference {
    pub const ALL: [GpuPreference; 3] = [
        GpuPreference::Auto,
        GpuPreference::PowerSaving,
        GpuPreference::HighPerformance,
    ];

    fn code(self) -> u8 {
        match self {
            GpuPreference::Auto => 0,
            GpuPreference::PowerSaving => 1,
            GpuPreference::HighPerformance => 2,
        }
    }

    fn from_code(code: &str) -> Self {
        match code.trim() {
            "1" => GpuPreference::PowerSaving,
            "2" => GpuPreference::HighPerformance,
            _ => GpuPreference::Auto,
        }
    }
}

const PREF_KEY: &str = "GpuPreference";

/// Reads the preference out of a `UserGpuPreferences` value.
pub fn parse_gpu_preference(data: &str) -> GpuPreference {
    data.split(';')
        .filter_map(|pair| pair.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(PREF_KEY))
        .map(|(_, v)| GpuPreference::from_code(v))
        .unwrap_or_default()
}

/// Rewrites a `UserGpuPreferences` value with `pref`, keeping the other
/// pairs Windows stores there. `None` means the value can be deleted.
pub fn with_gpu_preference(data: &str, pref: GpuPreference) -> Option<String> {
    let mut out: String = data
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            pair.split_once('=')
                .is_none_or(|(k, _)| !k.trim().eq_ignore_ascii_case(PREF_KEY))
        })
        .map(|pair| format!("{pair};"))
        .collect();
    if pref != GpuPreference::Auto {
        out.insert_str(0, &format!("{PREF_KEY}={};", pref.code()));
    }
    (!out.is_empty()).then_some(out)
}

/// True where the preference can be set (Windows).
pub fn gpu_preference_supported() -> bool {
    cfg!(windows)
}

/// The stored preference of the running executable.
pub fn gpu_preference() -> GpuPreference {
    imp::read()
        .map(|d| parse_gpu_preference(&d))
        .unwrap_or_default()
}

/// Stores the preference of the running executable; applies on next start.
pub fn set_gpu_preference(pref: GpuPreference) -> crate::Result<()> {
    let current = imp::read().unwrap_or_default();
    match with_gpu_preference(&current, pref) {
        Some(data) => imp::write(&data),
        None => imp::delete(),
    }
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    };
    use windows::core::{HSTRING, PCWSTR};

    use crate::Error;

    const SUBKEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

    fn exe() -> crate::Result<HSTRING> {
        let path = std::env::current_exe().map_err(Error::Io)?;
        Ok(HSTRING::from(path.as_os_str()))
    }

    pub fn read() -> Option<String> {
        let (subkey, name) = (HSTRING::from(SUBKEY), exe().ok()?);
        let mut size = 0u32;
        let probe = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &subkey,
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if probe != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &subkey,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn write(data: &str) -> crate::Result<()> {
        let wide: Vec<u16> = data.encode_utf16().chain([0]).collect();
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(SUBKEY),
                &exe()?,
                REG_SZ.0,
                Some(wide.as_ptr().cast()),
                (wide.len() * 2) as u32,
            )
        };
        status.ok().map_err(|e| Error::Io(e.into()))
    }

    pub fn delete() -> crate::Result<()> {
        let status = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(SUBKEY),
                PCWSTR(exe()?.as_ptr()),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        status.ok().map_err(|e| Error::Io(e.into()))
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn read() -> Option<String> {
        None
    }

    pub fn write(_: &str) -> crate::Result<()> {
        Ok(())
    }

    pub fn delete() -> crate::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_preference() {
        assert_eq!(parse_gpu_preference(""), GpuPreference::Auto);
        assert_eq!(
            parse_gpu_preference("GpuPreference=2;"),
            GpuPreference::HighPerformance
        );
        assert_eq!(
            parse_gpu_preference("SwapEffectUpgradeEnable=1;GpuPreference=1;"),
            GpuPreference::PowerSaving
        );
        assert_eq!(
            parse_gpu_preference("GpuPreference=0;"),
            GpuPreference::Auto
        );
    }

    #[test]
    fn rewrites_keeping_other_pairs() {
        assert_eq!(
            with_gpu_preference("", GpuPreference::HighPerformance).as_deref(),
            Some("GpuPreference=2;")
        );
        assert_eq!(
            with_gpu_preference(
                "SwapEffectUpgradeEnable=1;GpuPreference=2;",
                GpuPreference::PowerSaving
            )
            .as_deref(),
            Some("GpuPreference=1;SwapEffectUpgradeEnable=1;")
        );
        assert_eq!(
            with_gpu_preference("GpuPreference=2;", GpuPreference::Auto),
            None
        );
        assert_eq!(
            with_gpu_preference(
                "SwapEffectUpgradeEnable=1;GpuPreference=2;",
                GpuPreference::Auto
            )
            .as_deref(),
            Some("SwapEffectUpgradeEnable=1;")
        );
    }
}
