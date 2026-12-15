//! Any text given to the GUID parser: it never panics, and what it accepts formats back to the
//! same identifier.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::TenantId;

fuzz_target!(|text: &str| {
    if let Ok(id) = text.parse::<TenantId>() {
        let formatted = id.to_string();
        assert_eq!(formatted.len(), 36);
        assert_eq!(formatted, formatted.to_lowercase());
        assert_eq!(formatted, text.trim().to_lowercase());
        assert_eq!(formatted.parse::<TenantId>(), Ok(id));
        assert_eq!(TenantId::from_bytes(id.to_bytes()), Ok(id));
    }
});
