//! The calls into OpenSSL's CMS, and all of this crate's `unsafe`.
//!
//! Every function here takes and gives safe types, and nothing that belongs to OpenSSL leaves this file. What holds
//! for every block below:
//!
//! - A pointer passed in comes from a type of ours or of the `openssl` crate that owns it and lives until the call
//!   is over. Lengths are those of the slice the pointer is from, and were checked to fit into OpenSSL's `int`.
//! - What is called `get0` or `value` in OpenSSL still belongs to the structure it is in. It is copied, or used
//!   only while that structure lives.
//! - What a call takes over (`add0`, `set0`) is given up here at that moment, and only if the call succeeded.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_void};
use std::ptr::{self, NonNull};

use foreign_types::{ForeignType, ForeignTypeRef};
use my_mail_cms_envelope::{Attributes, Refused, Signed, is_attributes};
use openssl::asn1::{Asn1GeneralizedTimeRef, Asn1Time, Asn1TimeRef};
use openssl::hash::MessageDigest;
use openssl::lib_ctx::LibCtxRef;
use openssl::nid::Nid;
use openssl::pkey::{PKey, PKeyRef, Private};
use openssl::symm::Cipher;
use openssl::x509::store::X509StoreBuilderRef;
use openssl::x509::{X509, X509CrlRef, X509Ref};
use openssl_sys as ffi;
use zeroize::Zeroizing;

use crate::check::{Checked, Content, Facts, State};
use crate::{Certificate, Error, Memory, Recipient};

/// What `openssl-sys` does not declare. Every one was compared with `openssl/cms.h`, `openssl/crypto.h`,
/// `openssl/x509_vfy.h`, `openssl/pkcs12.h`, `openssl/x509.h` and `openssl/ec.h` of 3.5.10 and 4.0.4, which agree. (4.0 has more `const` in some; that changes nothing in the call.)
mod more {
    use super::{c_char, c_int, c_long, c_uchar, c_uint, c_void, ffi};

    pub(super) enum RecipientInfo {}
    pub(super) enum SignerInfo {}
    /// Something encrypted and the way how: `X509_SIG`.
    pub(super) enum X509Sig {}

    unsafe extern "C" {
        pub(super) fn CMS_dataInit(
            cms: *mut ffi::CMS_ContentInfo,
            content: *mut ffi::BIO,
        ) -> *mut ffi::BIO;
        pub(super) fn CMS_final(
            cms: *mut ffi::CMS_ContentInfo,
            data: *mut ffi::BIO,
            detached: *mut ffi::BIO,
            flags: c_uint,
        ) -> c_int;

        pub(super) fn CMS_decrypt_set1_pkey(
            cms: *mut ffi::CMS_ContentInfo,
            key: *mut ffi::EVP_PKEY,
            certificate: *mut ffi::X509,
        ) -> c_int;
        pub(super) fn CMS_decrypt_set1_key(
            cms: *mut ffi::CMS_ContentInfo,
            key: *mut c_uchar,
            length: usize,
            id: *const c_uchar,
            id_length: usize,
        ) -> c_int;
        pub(super) fn CMS_add0_recipient_key(
            cms: *mut ffi::CMS_ContentInfo,
            nid: c_int,
            key: *mut c_uchar,
            length: usize,
            id: *mut c_uchar,
            id_length: usize,
            date: *mut c_void,
            other_type: *mut ffi::ASN1_OBJECT,
            other: *mut c_void,
        ) -> *mut RecipientInfo;
        pub(super) fn CMS_RecipientInfo_encrypt(
            cms: *const ffi::CMS_ContentInfo,
            recipient: *mut RecipientInfo,
        ) -> c_int;
        pub(super) fn CMS_add1_recipient_cert(
            cms: *mut ffi::CMS_ContentInfo,
            certificate: *mut ffi::X509,
            flags: c_uint,
        ) -> *mut RecipientInfo;
        pub(super) fn CMS_RecipientInfo_get0_pkey_ctx(
            recipient: *mut RecipientInfo,
        ) -> *mut ffi::EVP_PKEY_CTX;
        pub(super) fn EVP_PKEY_CTX_set_ecdh_kdf_md(
            context: *mut ffi::EVP_PKEY_CTX,
            digest: *const ffi::EVP_MD,
        ) -> c_int;

        pub(super) fn CMS_add1_signer(
            cms: *mut ffi::CMS_ContentInfo,
            certificate: *mut ffi::X509,
            key: *mut ffi::EVP_PKEY,
            digest: *const ffi::EVP_MD,
            flags: c_uint,
        ) -> *mut SignerInfo;
        pub(super) fn CMS_add1_cert(
            cms: *mut ffi::CMS_ContentInfo,
            certificate: *mut ffi::X509,
        ) -> c_int;
        pub(super) fn CMS_add_simple_smimecap(
            list: *mut *mut ffi::OPENSSL_STACK,
            nid: c_int,
            key_length: c_int,
        ) -> c_int;
        pub(super) fn CMS_add_smimecap(
            signer: *mut SignerInfo,
            list: *mut ffi::OPENSSL_STACK,
        ) -> c_int;
        pub(super) fn X509_ALGOR_free(algorithm: *mut c_void);

        pub(super) fn CMS_get0_SignerInfos(
            cms: *mut ffi::CMS_ContentInfo,
        ) -> *mut ffi::OPENSSL_STACK;
        pub(super) fn CMS_get1_certs(cms: *mut ffi::CMS_ContentInfo) -> *mut ffi::OPENSSL_STACK;
        pub(super) fn CMS_set1_signers_certs(
            cms: *mut ffi::CMS_ContentInfo,
            certificates: *mut ffi::OPENSSL_STACK,
            flags: c_uint,
        ) -> c_int;
        pub(super) fn CMS_SignerInfo_get0_algs(
            signer: *mut SignerInfo,
            key: *mut *mut ffi::EVP_PKEY,
            certificate: *mut *mut ffi::X509,
            digest: *mut *mut ffi::X509_ALGOR,
            signature: *mut *mut ffi::X509_ALGOR,
        );
        pub(super) fn CMS_SignerInfo_verify(signer: *mut SignerInfo) -> c_int;
        pub(super) fn CMS_SignerInfo_verify_content(
            signer: *mut SignerInfo,
            chain: *mut ffi::BIO,
        ) -> c_int;
        pub(super) fn CMS_signed_get_attr_count(signer: *const SignerInfo) -> c_int;
        pub(super) fn CMS_signed_get0_data_by_OBJ(
            signer: *const SignerInfo,
            name: *const ffi::ASN1_OBJECT,
            last: c_int,
            kind: c_int,
        ) -> *mut c_void;
        pub(super) fn ASN1_TIME_diff(
            days: *mut c_int,
            seconds: *mut c_int,
            from: *const ffi::ASN1_TIME,
            to: *const ffi::ASN1_TIME,
        ) -> c_int;

        pub(super) fn X509_STORE_add_crl(
            store: *mut ffi::X509_STORE,
            list: *mut ffi::X509_CRL,
        ) -> c_int;

        pub(super) fn d2i_X509_ALGOR(
            place: *mut *mut ffi::X509_ALGOR,
            bytes: *mut *const c_uchar,
            length: c_long,
        ) -> *mut ffi::X509_ALGOR;
        pub(super) fn PKCS12_pbe_crypt_ex(
            way: *const ffi::X509_ALGOR,
            passphrase: *const c_char,
            passphrase_length: c_int,
            from: *const c_uchar,
            length: c_int,
            to: *mut *mut c_uchar,
            to_length: *mut c_int,
            encrypts: c_int,
            context: *mut ffi::OSSL_LIB_CTX,
            properties: *const c_char,
        ) -> *mut c_uchar;
        pub(super) fn PKCS12_verify_mac(
            file: *mut ffi::PKCS12,
            passphrase: *const c_char,
            length: c_int,
        ) -> c_int;
        pub(super) fn PKCS8_encrypt(
            nid: c_int,
            cipher: *const ffi::EVP_CIPHER,
            passphrase: *const c_char,
            passphrase_length: c_int,
            salt: *mut c_uchar,
            salt_length: c_int,
            rounds: c_int,
            key: *mut ffi::PKCS8_PRIV_KEY_INFO,
        ) -> *mut X509Sig;
        pub(super) fn i2d_X509_SIG(key: *const X509Sig, place: *mut *mut c_uchar) -> c_int;
        pub(super) fn X509_SIG_free(key: *mut X509Sig);

        pub(super) fn CRYPTO_secure_malloc_init(size: usize, smallest: usize) -> c_int;
        pub(super) fn CRYPTO_clear_free(
            memory: *mut c_void,
            length: usize,
            file: *const c_char,
            line: c_int,
        );
    }

    /// For `CMS_signed_get0_data_by_OBJ`: there is exactly one such attribute, and one value in it.
    pub(super) const THE_ONLY_ONE: c_int = -3;
    pub(super) const UTC_TIME: c_int = 23;
    pub(super) const GENERALIZED_TIME: c_int = 24;
    pub(super) const SEQUENCE: c_int = 16;
    pub(super) const OAEP_PADDING: c_int = 4;
    const _: () = assert!(size_of::<c_long>() >= size_of::<c_int>());
}

/// OpenSSL's memory for keys, in bytes. A private key of 8192 bits and what is computed with it fit many times.
const KEYS: usize = 256 * 1024;

pub(crate) fn protect_memory() -> Memory {
    ffi::init();
    // SAFETY: two numbers, both powers of two as they have to be. It is called once, behind a `OnceLock`.
    match unsafe { more::CRYPTO_secure_malloc_init(KEYS, 32) } {
        1 => Memory::Locked,
        2 => Memory::Unlocked,
        _ => {
            clear();
            Memory::None
        }
    }
}

/// Empties OpenSSL's list of failures.
fn clear() {
    // SAFETY: it touches only the list of this thread.
    unsafe { ffi::ERR_clear_error() }
}

/// The length for a call that takes an `int`.
fn length(bytes: &[u8]) -> Result<c_int, Error> {
    c_int::try_from(bytes.len()).map_err(|_| Error::TooLarge)
}

/// A CMS structure of ours.
struct Cms(NonNull<ffi::CMS_ContentInfo>);

impl Drop for Cms {
    fn drop(&mut self) {
        // SAFETY: it is ours alone, and this is its end.
        unsafe { ffi::CMS_ContentInfo_free(self.0.as_ptr()) }
    }
}

impl Cms {
    /// Takes over what a call has made.
    fn made(cms: *mut ffi::CMS_ContentInfo) -> Result<Self, Error> {
        NonNull::new(cms).map(Self).ok_or_else(Error::library)
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let length = c_long::from(length(bytes).ok()?);
        let mut place = bytes.as_ptr();
        // SAFETY: `place` is a local pointer to `length` bytes; the call moves it and reads no further.
        let cms = unsafe { ffi::d2i_CMS_ContentInfo(ptr::null_mut(), &raw mut place, length) };
        NonNull::new(cms).map(Self)
    }

    fn write(&self) -> Result<Vec<u8>, Error> {
        // SAFETY: without a place to write to it only counts.
        let length = unsafe { ffi::i2d_CMS_ContentInfo(self.as_ptr(), ptr::null_mut()) };
        let size = usize::try_from(length)
            .ok()
            .filter(|size| *size > 0)
            .ok_or_else(Error::library)?;
        let mut bytes = vec![0; size];
        let mut place = bytes.as_mut_ptr();
        // SAFETY: there is room for exactly what the same call has just counted, and nothing changed in between.
        let written = unsafe { ffi::i2d_CMS_ContentInfo(self.as_ptr(), &raw mut place) };
        if written == length {
            Ok(bytes)
        } else {
            Err(Error::library())
        }
    }

    fn as_ptr(&self) -> *mut ffi::CMS_ContentInfo {
        self.0.as_ptr()
    }
}

/// Something of OpenSSL's to read from or to write into, with everything behind it.
struct Bio(NonNull<ffi::BIO>);

impl Drop for Bio {
    fn drop(&mut self) {
        // SAFETY: the whole chain is ours alone.
        unsafe { ffi::BIO_free_all(self.0.as_ptr()) }
    }
}

impl Bio {
    /// Reads from these bytes. The caller keeps them until the `Bio` is dropped.
    fn over(bytes: &[u8]) -> Result<Self, Error> {
        let length = length(bytes)?;
        ffi::init();
        // SAFETY: it only ever reads from them. An empty slice has a pointer that is not null, as is asked for.
        let bio = unsafe { ffi::BIO_new_mem_buf(bytes.as_ptr().cast(), length) };
        NonNull::new(bio).map(Self).ok_or_else(Error::library)
    }

    /// Memory to write into.
    fn memory() -> Result<Self, Error> {
        // SAFETY: a plain constructor with its own kind.
        let bio = unsafe { ffi::BIO_new(ffi::BIO_s_mem()) };
        NonNull::new(bio).map(Self).ok_or_else(Error::library)
    }

    /// A copy of what was written.
    fn written(&self) -> Option<Zeroizing<Vec<u8>>> {
        let mut place = ptr::null_mut();
        // SAFETY: for a `Bio` of memory it gives its own place and how much is there.
        let length = unsafe { ffi::BIO_get_mem_data(self.0.as_ptr(), &raw mut place) };
        let length = usize::try_from(length).ok()?;
        if length == 0 {
            return Some(Zeroizing::default());
        }
        let place = NonNull::new(place)?;
        // SAFETY: so many bytes are there, and nothing writes while they are copied.
        let bytes = unsafe { std::slice::from_raw_parts(place.as_ptr().cast::<u8>(), length) };
        Some(Zeroizing::new(bytes.to_vec()))
    }

    fn as_ptr(&self) -> *mut ffi::BIO {
        self.0.as_ptr()
    }
}

/// A copy in memory of OpenSSL's, for a call that takes it over.
struct Handed(NonNull<c_uchar>, usize);

impl Handed {
    fn new(bytes: &[u8]) -> Option<Self> {
        // SAFETY: a plain allocation.
        let place = unsafe { ffi::OPENSSL_malloc(bytes.len()) };
        let place = NonNull::new(place.cast::<c_uchar>())?;
        // SAFETY: the new memory is as long as the slice and lies elsewhere.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), place.as_ptr(), bytes.len()) };
        Some(Self(place, bytes.len()))
    }

    /// The call has it now.
    fn give(self) {
        std::mem::forget(self);
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        // SAFETY: it is from `OPENSSL_malloc`, that long, and nobody took it.
        unsafe { more::CRYPTO_clear_free(self.0.as_ptr().cast(), self.1, c"".as_ptr(), 0) }
    }
}

/// The name of the one entry `cms-envelope` writes.
const ONCE: &[u8] = b"once";

/// Takes the message's key out with a private key and adds an entry for it, wrapped with `once`. `header` is a
/// message with one entry and without content that we have written ourselves.
///
/// `None` if the key does not fit, and that says something about the entry: whoever calls this must not show it.
pub(crate) fn rewrap(header: &[u8], key: &PKey<Private>, once: &[u8]) -> Option<Vec<u8>> {
    let done = (|| {
        let cms = Cms::read(header)?;
        // SAFETY: the key belongs to the caller; the call counts its own use of it.
        let taken =
            unsafe { more::CMS_decrypt_set1_pkey(cms.as_ptr(), key.as_ptr(), ptr::null_mut()) };
        if taken != 1 {
            return None;
        }
        let (own, name) = (Handed::new(once)?, Handed::new(ONCE)?);
        // SAFETY: both copies are from OpenSSL's allocator. It takes them over if it succeeds and leaves them if not.
        let entry = unsafe {
            more::CMS_add0_recipient_key(
                cms.as_ptr(),
                0,
                own.0.as_ptr(),
                own.1,
                name.0.as_ptr(),
                name.1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if entry.is_null() {
            return None;
        }
        own.give();
        name.give();
        // SAFETY: the entry belongs to this message.
        if unsafe { more::CMS_RecipientInfo_encrypt(cms.as_ptr(), entry) } != 1 {
            return None;
        }
        cms.write().ok()
    })();
    clear();
    done
}

/// Opens content that stands beside its message with the key `once` that its one entry is wrapped with.
pub(crate) fn decrypt(message: &[u8], once: &[u8], content: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let done = (|| {
        let cms = Cms::read(message)?;
        let mut own = Zeroizing::new(once.to_vec());
        // SAFETY: the key is only read, although the call does not say so, and forgotten before it returns.
        let taken = unsafe {
            more::CMS_decrypt_set1_key(
                cms.as_ptr(),
                own.as_mut_ptr(),
                own.len(),
                ONCE.as_ptr(),
                ONCE.len(),
            )
        };
        if taken != 1 {
            return None;
        }
        let (from, to) = (Bio::over(content).ok()?, Bio::memory().ok()?);
        // SAFETY: both ends live until after the call, which takes neither over.
        let opened = unsafe {
            ffi::CMS_decrypt(
                cms.as_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                from.as_ptr(),
                to.as_ptr(),
                ffi::CMS_BINARY,
            )
        };
        if opened != 1 {
            return None;
        }
        to.written()
    })();
    clear();
    done
}

pub(crate) fn encrypt(
    content: &[u8],
    recipients: &[Recipient],
    cipher: Cipher,
) -> Result<Vec<u8>, Error> {
    let from = Bio::over(content)?;
    let flags = ffi::CMS_BINARY | ffi::CMS_PARTIAL;
    // SAFETY: without certificates and data it makes an empty message for this cipher, which is a constant.
    let cms = Cms::made(unsafe {
        ffi::CMS_encrypt(ptr::null_mut(), ptr::null_mut(), cipher.as_ptr(), flags)
    })?;
    let sha256 = MessageDigest::sha256().as_ptr();
    for recipient in recipients {
        let certificate = recipient.certificate.0.as_ptr();
        // SAFETY: the certificate is counted, not taken. The entry belongs to the message.
        let entry =
            unsafe { more::CMS_add1_recipient_cert(cms.as_ptr(), certificate, ffi::CMS_KEY_PARAM) };
        if entry.is_null() {
            return Err(Error::library());
        }
        // SAFETY: the entry was made with the flag that gives it such a context, which belongs to it.
        let settings = unsafe { more::CMS_RecipientInfo_get0_pkey_ctx(entry) };
        if settings.is_null() {
            return Err(Error::library());
        }
        let is_rsa = recipient
            .certificate
            .0
            .public_key()
            .is_ok_and(|key| key.id() == openssl::pkey::Id::RSA);
        // SAFETY: settings of a context that lives as long as the message, with constants. The first two belong
        // to RSA and the last to a curve, and the key is of that kind.
        let set = unsafe {
            match (is_rsa, recipient.oaep) {
                (true, false) => true,
                (true, true) => {
                    // The mask uses the same hash if nothing else is said.
                    ffi::EVP_PKEY_CTX_set_rsa_padding(settings, more::OAEP_PADDING) == 1
                        && ffi::EVP_PKEY_CTX_set_rsa_oaep_md(settings, sha256) == 1
                }
                // RFC 8551 asks for this one; without it OpenSSL takes SHA-1.
                (false, _) => more::EVP_PKEY_CTX_set_ecdh_kdf_md(settings, sha256) == 1,
            }
        };
        if !set {
            return Err(Error::library());
        }
    }
    // SAFETY: it reads the content to its end and writes it into the message.
    let done = unsafe {
        more::CMS_final(
            cms.as_ptr(),
            from.as_ptr(),
            ptr::null_mut(),
            ffi::CMS_BINARY,
        )
    };
    if done != 1 {
        return Err(Error::library());
    }
    cms.write()
}

/// What we can read, the best first.
const CAPABILITIES: [(Nid, c_int); 4] = [
    (Nid::AES_256_GCM, -1),
    (Nid::AES_128_GCM, -1),
    (Nid::AES_256_CBC, -1),
    (Nid::AES_128_CBC, -1),
];

pub(crate) fn sign(
    content: &[u8],
    key: &PKeyRef<Private>,
    certificate: &X509Ref,
    above: &[&X509Ref],
    digest: MessageDigest,
) -> Result<Vec<u8>, Error> {
    let from = Bio::over(content)?;
    let flags = ffi::CMS_BINARY | ffi::CMS_DETACHED | ffi::CMS_PARTIAL;
    // SAFETY: without a signer and data it makes an empty message.
    let cms = Cms::made(unsafe {
        ffi::CMS_sign(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            flags,
        )
    })?;
    // SAFETY: certificate and key are counted, not taken. The signature belongs to the message.
    let signer = unsafe {
        more::CMS_add1_signer(
            cms.as_ptr(),
            certificate.as_ptr(),
            key.as_ptr(),
            digest.as_ptr(),
            flags | ffi::CMS_NOSMIMECAP,
        )
    };
    if signer.is_null() {
        return Err(Error::library());
    }
    for one in above {
        // SAFETY: the certificate is counted, not taken.
        if unsafe { more::CMS_add1_cert(cms.as_ptr(), one.as_ptr()) } != 1 {
            return Err(Error::library());
        }
    }
    let mut list = ptr::null_mut();
    // SAFETY: the first call makes the list, the others add to it. It is written into the signature, not taken,
    // and freed here with everything in it.
    let told = unsafe {
        let made = CAPABILITIES.iter().all(|(cipher, length)| {
            more::CMS_add_simple_smimecap(&raw mut list, cipher.as_raw(), *length) == 1
        });
        let told = made && more::CMS_add_smimecap(signer, list) == 1;
        if !list.is_null() {
            ffi::OPENSSL_sk_pop_free(list, Some(more::X509_ALGOR_free));
        }
        told
    };
    if !told {
        return Err(Error::library());
    }
    // SAFETY: it reads the content to its end and signs.
    let done = unsafe {
        more::CMS_final(
            cms.as_ptr(),
            from.as_ptr(),
            ptr::null_mut(),
            ffi::CMS_BINARY | ffi::CMS_DETACHED,
        )
    };
    if done != 1 {
        return Err(Error::library());
    }
    cms.write()
}

/// How many are in a list of OpenSSL's, 0 for none.
fn count(list: *const ffi::OPENSSL_STACK) -> usize {
    // SAFETY: the list belongs to a message that is alive, or is null, for which the call gives -1.
    usize::try_from(unsafe { ffi::OPENSSL_sk_num(list) }).unwrap_or(0)
}

/// Those in a list, as pointers. They belong to whoever has the list.
fn each<T>(list: *const ffi::OPENSSL_STACK) -> impl Iterator<Item = *mut T> {
    (0..count(list)).filter_map(move |at| {
        // SAFETY: `at` is in the list, which is not changed meanwhile.
        let one = unsafe { ffi::OPENSSL_sk_value(list, c_int::try_from(at).ok()?) };
        (!one.is_null()).then_some(one.cast())
    })
}

/// A list of certificates of our own.
struct Certificates(*mut ffi::OPENSSL_STACK);

impl Drop for Certificates {
    fn drop(&mut self) {
        unsafe extern "C" fn free(one: *mut c_void) {
            // SAFETY: the list has only certificates, each counted for it.
            unsafe { ffi::X509_free(one.cast()) }
        }
        if !self.0.is_null() {
            // SAFETY: the list is ours alone.
            unsafe { ffi::OPENSSL_sk_pop_free(self.0, Some(free)) }
        }
    }
}

/// A certificate that belongs to somebody else, for ourselves too.
fn keep(certificate: *mut ffi::X509) -> Option<X509> {
    if certificate.is_null() {
        return None;
    }
    // SAFETY: it is alive, and counted once more for the value that is made of it.
    unsafe { (ffi::X509_up_ref(certificate) == 1).then(|| X509::from_ptr(certificate)) }
}

pub(crate) fn check(
    message: &[u8],
    content: Content<'_>,
    known: &[Certificate],
) -> Result<Checked, Error> {
    let done = check_all(message, content, known);
    // What was wrong is in the result; the list of failures would be read by the next call.
    clear();
    done
}

fn check_all(
    message: &[u8],
    content: Content<'_>,
    known: &[Certificate],
) -> Result<Checked, Error> {
    let read = Signed::read(message).map_err(|refused| match refused {
        Refused::NotMail => Error::NotMail,
        Refused::TooLarge => Error::TooLarge,
        _ => Error::Damaged,
    })?;
    // Were it in both places, two programs could show two different texts under one signature.
    let text = match (content, read.content) {
        (Content::Beside(_), None) => None,
        // The same bytes are checked and shown: what we have read, not what OpenSSL reads.
        (Content::Inside, Some(pieces)) => Some(pieces.collect::<Vec<_>>().concat()),
        _ => return Err(Error::Damaged),
    };
    let bytes = match (content, &text) {
        (Content::Beside(bytes), _) => bytes,
        (Content::Inside, text) => text.as_deref().unwrap_or_default(),
    };
    let cms = Cms::read(message).ok_or(Error::Damaged)?;

    // SAFETY: the list belongs to the message.
    let signers = unsafe { more::CMS_get0_SignerInfos(cms.as_ptr()) };
    // OpenSSL and we have to speak of the same signatures.
    if count(signers) != read.signatures.len() {
        return Err(Error::Damaged);
    }
    // SAFETY: a new list, with every certificate counted for it.
    let inside = Certificates(unsafe { more::CMS_get1_certs(cms.as_ptr()) });

    // SAFETY: the list holds one count of each certificate from the moment it was added.
    let others = unsafe {
        let list = Certificates(ffi::OPENSSL_sk_new_null());
        for one in known {
            let one = one.0.as_ptr();
            if ffi::X509_up_ref(one) != 1 {
                return Err(Error::library());
            }
            if ffi::OPENSSL_sk_push(list.0, one.cast()) == 0 {
                ffi::X509_free(one);
                return Err(Error::library());
            }
        }
        list
    };
    // SAFETY: it looks in the message and in this list, and counts those it uses. How many it found is not asked:
    // each signature says so itself below.
    unsafe { more::CMS_set1_signers_certs(cms.as_ptr(), others.0, 0) };

    // First the content goes through once, for all hashes together.
    let chain = digest(&cms, bytes)?;
    let is_attributes = is_attributes(bytes);
    let signers = each::<more::SignerInfo>(signers)
        .zip(&read.signatures)
        .map(|(signer, read)| {
            let facts = facts(signer);
            let state = if read.digest.is_none() || !read.is_known {
                State::Unsupported
            } else if read.attributes == Attributes::Wrong
                || read.attributes == Attributes::Missing && is_attributes
            {
                State::Wrong
            } else if facts.certificate.is_none() {
                State::NoCertificate
            } else if let Some(chain) = &chain {
                state(signer, chain)
            } else {
                State::Unsupported
            };
            facts.with(state, *read)
        })
        .collect();
    Ok(Checked {
        signers,
        certificates: each(inside.0).filter_map(keep).map(Certificate).collect(),
        content: text,
    })
}

/// Puts the content through the hashes that the message names. `None` if this OpenSSL does not know one of them by that
/// name: 4.0 for example knows only a hash's own name, and not the one of a signature with it.
fn digest(cms: &Cms, content: &[u8]) -> Result<Option<Bio>, Error> {
    let source = Bio::over(content)?;
    // SAFETY: it puts the hashes in front of what it is given, also if the message has a content of its own.
    let chain = unsafe { more::CMS_dataInit(cms.as_ptr(), source.as_ptr()) };
    let Some(chain) = NonNull::new(chain).map(Bio) else {
        return Ok(None);
    };
    // It hangs on the chain now and ends with it.
    std::mem::forget(source);

    let mut piece = Zeroizing::new(vec![0_u8; 64 * 1024]);
    let mut all = 0;
    loop {
        let room = length(&piece)?;
        // SAFETY: there is so much room.
        let count = unsafe { ffi::BIO_read(chain.as_ptr(), piece.as_mut_ptr().cast(), room) };
        match usize::try_from(count) {
            Ok(count) if count > 0 => all += count,
            Ok(_) if all == content.len() => return Ok(Some(chain)),
            _ => return Err(Error::library()),
        }
    }
}

/// Whether one signature is right, in the two steps OpenSSL itself takes (`CMS_verify`).
fn state(signer: *mut more::SignerInfo, chain: &Bio) -> State {
    // SAFETY: the signature belongs to a message that is alive and has its certificate. The chain has read all of
    // the content.
    unsafe {
        // Most sign a list of facts about the content, its hash among them. Then that list has to be right first.
        let has_list = more::CMS_signed_get_attr_count(signer) >= 0;
        if has_list && more::CMS_SignerInfo_verify(signer) != 1 {
            return State::Wrong;
        }
        match more::CMS_SignerInfo_verify_content(signer, chain.as_ptr()) {
            1 => State::Fits,
            0 if has_list => State::OtherContent,
            _ => State::Wrong,
        }
    }
}

fn facts(signer: *mut more::SignerInfo) -> Facts {
    let mut certificate = ptr::null_mut();
    // SAFETY: the signature is alive. What it is not asked for is null, as it allows.
    unsafe {
        more::CMS_SignerInfo_get0_algs(
            signer,
            ptr::null_mut(),
            &raw mut certificate,
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
    let attribute = |name: Nid, kind| {
        // SAFETY: names are constants of OpenSSL's. It gives the value only if it is of this kind, or null.
        unsafe {
            let name = ffi::OBJ_nid2obj(name.as_raw());
            more::CMS_signed_get0_data_by_OBJ(signer, name, more::THE_ONLY_ONE, kind)
        }
    };
    let time = [more::UTC_TIME, more::GENERALIZED_TIME]
        .into_iter()
        .map(|kind| attribute(Nid::PKCS9_SIGNINGTIME, kind))
        .find(|time| !time.is_null());
    let capabilities = attribute(Nid::SMIMECAPABILITIES, more::SEQUENCE);
    Facts {
        certificate: keep(certificate),
        // SAFETY: a value of one of the two kinds that `ASN1_TIME` stands for, in a signature that is alive.
        claimed_time: time.and_then(|time| seconds(unsafe { Asn1TimeRef::from_ptr(time.cast()) })),
        capabilities: NonNull::new(capabilities.cast::<ffi::ASN1_STRING>()).map(|list| {
            // SAFETY: a value of this kind is a string with its own length, in a signature that is alive.
            unsafe {
                let place = ffi::ASN1_STRING_get0_data(list.as_ptr());
                let length = ffi::ASN1_STRING_length(list.as_ptr());
                match usize::try_from(length) {
                    Ok(length) if length > 0 && !place.is_null() => {
                        std::slice::from_raw_parts(place, length).to_vec()
                    }
                    _ => Vec::new(),
                }
            }
        }),
    }
}

/// Seconds since 1970.
pub(crate) fn seconds(time: &Asn1TimeRef) -> Option<i64> {
    let start = Asn1Time::from_unix(0).ok()?;
    let (mut days, mut seconds) = (0, 0);
    // SAFETY: two times and two places for numbers. It fails for a time that is none.
    let done = unsafe {
        more::ASN1_TIME_diff(
            &raw mut days,
            &raw mut seconds,
            start.as_ptr(),
            time.as_ptr(),
        )
    };
    (done == 1).then(|| i64::from(days) * 86_400 + i64::from(seconds))
}

/// The same for the other way of writing a time.
pub(crate) fn general_seconds(time: &Asn1GeneralizedTimeRef) -> Option<i64> {
    // SAFETY: both are the same structure, whose own field says which of the two it is. OpenSSL's functions for
    // `ASN1_TIME` take either. It lives as long as `time`.
    seconds(unsafe { Asn1TimeRef::from_ptr(time.as_ptr().cast()) })
}

/// Whether a list has only what is new since another one (RFC 5280, 5.2.4).
pub(crate) fn is_only_new(list: &X509CrlRef) -> bool {
    // SAFETY: the list is ours, and is only looked through.
    let at = unsafe { ffi::X509_CRL_get_ext_by_NID(list.as_ptr(), ffi::NID_delta_crl, -1) };
    at >= 0
}

/// Gives a store a list of certificates that were taken back.
pub(crate) fn add_list(store: &mut X509StoreBuilderRef, list: &X509CrlRef) -> Option<()> {
    // SAFETY: two structures of ours. The store keeps the list by counting it once more.
    let done = unsafe { more::X509_STORE_add_crl(store.as_ptr(), list.as_ptr()) };
    (done == 1).then_some(())
}

/// A passphrase for a call that takes one with its length. None at all is something else than an empty one.
fn passphrase(passphrase: Option<&[u8]>) -> Result<(*const c_char, c_int), Error> {
    passphrase.map_or(Ok((ptr::null(), 0)), |one| {
        Ok((one.as_ptr().cast(), length(one)?))
    })
}

/// Whether the seal of a key file fits this passphrase. A file that cannot be read has none that fits.
pub(crate) fn check_seal(file: &[u8], with: Option<&[u8]>) -> bool {
    struct File(NonNull<ffi::PKCS12>);
    impl Drop for File {
        fn drop(&mut self) {
            // SAFETY: it is ours alone, and this is its end.
            unsafe { ffi::PKCS12_free(self.0.as_ptr()) }
        }
    }
    let (Ok(size), Ok((with, with_length))) = (length(file), passphrase(with)) else {
        return false;
    };
    ffi::init();
    let mut place = file.as_ptr();
    // SAFETY: `place` is a local pointer to `size` bytes; the call moves it and reads no further.
    let read = unsafe { ffi::d2i_PKCS12(ptr::null_mut(), &raw mut place, size.into()) };
    let fits = NonNull::new(read).map(File).is_some_and(|file| {
        // SAFETY: the file is ours, and the passphrase as long as is said, or none.
        unsafe { more::PKCS12_verify_mac(file.0.as_ptr(), with, with_length) == 1 }
    });
    clear();
    fits
}

/// Opens something that is under a passphrase, as `way` says. `context` is where OpenSSL looks for the cipher.
pub(crate) fn unprotect(
    way: &[u8],
    locked: &[u8],
    with: Option<&[u8]>,
    context: Option<&LibCtxRef>,
) -> Option<Zeroizing<Vec<u8>>> {
    struct Way(NonNull<ffi::X509_ALGOR>);
    impl Drop for Way {
        fn drop(&mut self) {
            // SAFETY: it is ours alone, and this is its end.
            unsafe { more::X509_ALGOR_free(self.0.as_ptr().cast()) }
        }
    }
    let (size, (with, with_length)) = (length(locked).ok()?, passphrase(with).ok()?);
    let way_size = c_long::from(length(way).ok()?);
    ffi::init();
    let mut place = way.as_ptr();
    // SAFETY: `place` is a local pointer to `way_size` bytes; the call moves it and reads no further.
    let way = unsafe { more::d2i_X509_ALGOR(ptr::null_mut(), &raw mut place, way_size) };
    let way = Way(NonNull::new(way)?);
    let context = context.map_or(ptr::null_mut(), ForeignTypeRef::as_ptr);
    let (mut out, mut out_size) = (ptr::null_mut(), 0);
    // SAFETY: everything read is alive and as long as is said. The call allocates `out` itself and says how much is in
    // it; if it fails, it has freed that and leaves nothing there.
    let done = unsafe {
        more::PKCS12_pbe_crypt_ex(
            way.0.as_ptr(),
            with,
            with_length,
            locked.as_ptr(),
            size,
            &raw mut out,
            &raw mut out_size,
            0,
            context,
            ptr::null(),
        )
    };
    let done = NonNull::new(done)?;
    let out_size = usize::try_from(out_size).ok()?;
    // SAFETY: the call succeeded, so so many bytes are there, in memory of OpenSSL's that is ours now.
    let bytes = unsafe { std::slice::from_raw_parts(done.as_ptr(), out_size) };
    let copy = Zeroizing::new(bytes.to_vec());
    drop(Handed(done, out_size));
    Some(copy)
}

/// Writes a private key under a passphrase: PKCS #8 with PBES2, AES-256 and PBKDF2 with HMAC-SHA-256.
pub(crate) fn protect(key: &PKeyRef<Private>, with: &[u8], rounds: u32) -> Result<Vec<u8>, Error> {
    struct Plain(NonNull<ffi::PKCS8_PRIV_KEY_INFO>);
    impl Drop for Plain {
        fn drop(&mut self) {
            // SAFETY: it is ours alone, and this is its end. OpenSSL wipes the key in it.
            unsafe { ffi::PKCS8_PRIV_KEY_INFO_free(self.0.as_ptr()) }
        }
    }
    struct Protected(NonNull<more::X509Sig>);
    impl Drop for Protected {
        fn drop(&mut self) {
            // SAFETY: it is ours alone, and this is its end.
            unsafe { more::X509_SIG_free(self.0.as_ptr()) }
        }
    }
    let rounds = c_int::try_from(rounds).map_err(|_| Error::Unusable)?;
    let (with, with_length) = passphrase(Some(with))?;
    let mut salt = [0; 16];
    openssl::rand::rand_bytes(&mut salt).map_err(|why| Error::of(&why))?;
    // SAFETY: the key is alive, and the call makes something new of it.
    let plain = unsafe { ffi::EVP_PKEY2PKCS8(key.as_ptr()) };
    let plain = Plain(NonNull::new(plain).ok_or_else(Error::library)?);
    // SAFETY: all of it is alive and as long as is said; the salt is only read. -1 asks for PBES2 with the cipher.
    let protected = unsafe {
        more::PKCS8_encrypt(
            -1,
            Cipher::aes_256_cbc().as_ptr(),
            with,
            with_length,
            salt.as_mut_ptr(),
            16,
            rounds,
            plain.0.as_ptr(),
        )
    };
    let protected = Protected(NonNull::new(protected).ok_or_else(Error::library)?);
    // SAFETY: without a place to write to it only counts.
    let size = unsafe { more::i2d_X509_SIG(protected.0.as_ptr(), ptr::null_mut()) };
    let room = usize::try_from(size).map_err(|_| Error::library())?;
    let mut bytes = vec![0; room];
    let mut place = bytes.as_mut_ptr();
    // SAFETY: there is room for exactly what the same call has just counted, and nothing changed in between.
    let written = unsafe { more::i2d_X509_SIG(protected.0.as_ptr(), &raw mut place) };
    if written == size && size > 0 {
        Ok(bytes)
    } else {
        Err(Error::library())
    }
}
