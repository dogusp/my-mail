//! What a text says of which a part is missing: a quote or a copied draft that is too long for the editor, an automatic reply
//! or a signature that is, and what was pasted and came only as words. All of them take their words from here.

/// Approved by the owner, 2026-12-24 (DESIGN §6).
pub(crate) const SENTENCE: &str =
    "This text is too long to show in full here, so a part of it is missing.";

/// What stands above a text; empty when there is nothing to say.
pub(crate) fn words(is_missing: bool) -> &'static str {
    if is_missing { SENTENCE } else { "" }
}
