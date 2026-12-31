//! What the region of the computer says.
//!
//! The paper size a new folio starts with. The format's default is A4;
//! a new folio records the user's regional paper so every machine prints it
//! the same way.

/// `"letter"` where the user's region uses US Letter, otherwise `"a4"`.
pub(crate) fn regional() -> &'static str {
    if uses_letter() { "letter" } else { "a4" }
}

/// Regions whose paper is US Letter: CLDR supplementalData.xml,
/// `<paperSize type="US-Letter" territories="…"/>` (unicode-org/cldr main,
/// read 2 Dec 2026). Every other region uses A4.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn letter_region(region: &str) -> bool {
    matches!(
        region,
        "BZ" | "CA"
            | "CL"
            | "CO"
            | "CR"
            | "GT"
            | "MX"
            | "NI"
            | "PA"
            | "PH"
            | "PR"
            | "SV"
            | "US"
            | "VE"
    )
}

#[cfg(target_os = "macos")]
fn uses_letter() -> bool {
    use objc2_foundation::{NSLocale, NSLocaleCountryCode, NSString};

    let locale = NSLocale::currentLocale();
    // SAFETY: NSLocaleCountryCode is a static key that Foundation defines.
    let region = locale.objectForKey(unsafe { NSLocaleCountryCode });
    region
        .and_then(|region| region.downcast::<NSString>().ok())
        .is_some_and(|region| letter_region(&region.to_string()))
}

#[cfg(target_os = "windows")]
fn uses_letter() -> bool {
    use windows_sys::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_IPAPERSIZE, LOCALE_RETURN_NUMBER,
    };

    // Windows keeps the user's paper size as a regional setting: 1 is US
    // Letter, 9 is A4.
    let mut value = [0u16; 2];
    // SAFETY: a null locale name means the user's default locale, and the
    // buffer holds the two UTF-16 units of the returned number.
    let written = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            LOCALE_IPAPERSIZE | LOCALE_RETURN_NUMBER,
            value.as_mut_ptr(),
            2,
        )
    };
    written == 2 && u32::from(value[0]) | u32::from(value[1]) << 16 == 1
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn uses_letter() -> bool {
    false
}

/// What this computer writes between thousands and before decimals.
#[cfg(target_os = "macos")]
pub(crate) fn number_signs() -> (char, char) {
    use objc2_foundation::NSLocale;

    let locale = NSLocale::currentLocale();
    let sign = |text: String, usual| text.chars().next().unwrap_or(usual);
    (
        sign(locale.groupingSeparator().to_string(), ','),
        sign(locale.decimalSeparator().to_string(), '.'),
    )
}

#[cfg(target_os = "windows")]
pub(crate) fn number_signs() -> (char, char) {
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SDECIMAL, LOCALE_STHOUSAND};

    let sign = |which, usual| {
        let mut text = [0u16; 8];
        // SAFETY: a null locale name means the user's default locale, and the buffer has the
        // length that is given.
        let written = unsafe {
            GetLocaleInfoEx(
                std::ptr::null(),
                which,
                text.as_mut_ptr(),
                text.len() as i32,
            )
        };
        let sign = char::from_u32(u32::from(text[0]));
        sign.filter(|_| written > 1).unwrap_or(usual)
    };
    (sign(LOCALE_STHOUSAND, ','), sign(LOCALE_SDECIMAL, '.'))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn number_signs() -> (char, char) {
    (',', '.')
}

#[cfg(test)]
mod tests {
    #[test]
    fn letter_regions_follow_cldr() {
        for region in ["US", "CA", "MX", "PH"] {
            assert!(super::letter_region(region), "{region}");
        }
        for region in ["GB", "ES", "DE", "AU", "IN", "001", ""] {
            assert!(!super::letter_region(region), "{region}");
        }
        assert!(matches!(super::regional(), "a4" | "letter"));
    }

    #[test]
    fn a_new_folio_records_the_regional_paper() {
        let recovery = tempfile::tempdir().unwrap();
        let (_staging, folio) = crate::documents::StagedFolio::new(recovery.path()).unwrap();
        let fields = folio.fields().unwrap();
        assert_eq!(fields.value("paper"), Some(super::regional()));
        assert_eq!(fields.iter().count(), 1);
    }
}
