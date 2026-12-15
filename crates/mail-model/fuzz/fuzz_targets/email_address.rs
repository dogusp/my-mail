//! Any text given to the address parser: it never panics, and what it accepts keeps the type's
//! promises, among them that no invisible character is in it.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::{
    EmailAddress, MAX_ADDRESS_LEN, MAX_DOMAIN_LEN, MAX_LOCAL_PART_LEN, is_default_ignorable,
};

fuzz_target!(|text: &str| {
    if let Ok(address) = text.parse::<EmailAddress>() {
        assert!(address.as_str().len() <= MAX_ADDRESS_LEN);
        assert!(address.local_part().len() <= MAX_LOCAL_PART_LEN);
        assert!(address.domain().len() <= MAX_DOMAIN_LEN);
        assert_eq!(address.domain(), address.domain().to_lowercase());
        assert!(!address.as_str().chars().any(is_default_ignorable));
        assert_eq!(
            address.as_str(),
            format!("{}@{}", address.local_part(), address.domain())
        );
        assert_eq!(
            address.as_str().parse::<EmailAddress>().as_ref(),
            Ok(&address)
        );
    }
});
