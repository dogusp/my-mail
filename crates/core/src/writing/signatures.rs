//! The user's signatures in memory, with the pictures in them.
//!
//! A signature is stored as HTML with its pictures inside (`data:`), so that it is whole by itself.
//! In a mail each picture is a part of its own, known by a Content-ID; those are given when the
//! signatures are read at the start and stay the same while my-mail runs, because the editors know the
//! pictures by them.

use std::collections::HashMap;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use my_mail_compose::{
    DraftSignature, EmbeddedPicture, Fragment, PictureSource, SignatureId, TextTooLong,
};
use my_mail_model::AccountId;
use my_mail_store::{Signature, SignatureChoice, Store, StoreError};

use super::record::{picture_name, picture_source};
use super::view::{AccountSignatures, SignatureRow, Signatures};

struct Kept {
    id: i64,
    name: String,
    position: i64,
    content: Fragment,
    /// Whether a part of it is missing in `content`.
    is_cut: bool,
    /// All of it, as it is stored, until the user changes it: a new name must not cut it short.
    stored: Option<String>,
}

impl Kept {
    fn row(&self, pictures: &HashMap<String, EmbeddedPicture>) -> Signature {
        Signature {
            id: self.id,
            name: self.name.clone(),
            html: match &self.stored {
                Some(html) => html.clone(),
                None => whole(&self.content, pictures),
            },
            position: self.position,
        }
    }
}

/// The HTML with its pictures inside.
fn whole(content: &Fragment, pictures: &HashMap<String, EmbeddedPicture>) -> String {
    content.for_editor(|source| match source {
        PictureSource::Remote(url) => url.clone(),
        PictureSource::Inline(id) => pictures.get(id).map_or_else(String::new, |picture| {
            let bytes = BASE64_STANDARD.encode(&picture.bytes);
            format!("data:{};base64,{bytes}", picture.media_type)
        }),
    })
}

/// Every signature.
#[derive(Default)]
pub(super) struct Shelf {
    all: Vec<Kept>,
    choices: Vec<SignatureChoice>,
    pictures: HashMap<String, EmbeddedPicture>,
    /// What "Undo" brings back.
    removed: Option<(Kept, Vec<SignatureChoice>)>,
}

impl Shelf {
    pub(super) async fn load(store: &Store) -> Result<Self, StoreError> {
        let (rows, choices) = store.signatures().await?;
        let read = move || {
            let mut shelf = Self {
                choices,
                ..Self::default()
            };
            for row in rows {
                let read = Fragment::from_mail(&row.html);
                shelf.add_pictures(read.embedded);
                shelf.all.push(Kept {
                    id: row.id,
                    name: row.name,
                    position: row.position,
                    content: read.fragment,
                    is_cut: read.is_cut,
                    stored: read.is_cut.then_some(row.html),
                });
            }
            shelf
        };
        tokio::task::spawn_blocking(read)
            .await
            .map_err(|_| StoreError::Interrupted)
    }

    /// Reads the choices again: accounts came or went.
    pub(super) async fn reload_choices(&mut self, store: &Store) -> Result<(), StoreError> {
        self.choices = store.signatures().await?.1;
        Ok(())
    }

    fn add_pictures(&mut self, pictures: Vec<EmbeddedPicture>) {
        self.pictures.extend(
            pictures
                .into_iter()
                .map(|picture| (picture.content_id.clone(), picture)),
        );
    }

    pub(super) fn add_picture(&mut self, picture: EmbeddedPicture) {
        self.add_pictures(vec![picture]);
    }

    /// What the compose crate compares a draft's signature with.
    pub(super) fn known(&self) -> Vec<(SignatureId, Fragment)> {
        self.all
            .iter()
            .map(|kept| (SignatureId(kept.id), kept.content.clone()))
            .collect()
    }

    /// A signature for a draft; none when it says nothing or is gone.
    pub(super) fn get(&self, id: SignatureId) -> DraftSignature {
        self.all
            .iter()
            .find(|kept| kept.id == id.0 && !kept.content.is_empty())
            .map_or(DraftSignature::None, |kept| DraftSignature::Kept {
                id,
                content: kept.content.clone(),
            })
    }

    /// The one `account` starts with, for new mail or for a reply or a forward.
    pub(super) fn default_for(&self, account: AccountId, is_answer: bool) -> DraftSignature {
        self.choices
            .iter()
            .find(|choice| choice.account == account)
            .and_then(|choice| {
                if is_answer {
                    choice.for_answers
                } else {
                    choice.for_new
                }
            })
            .map_or(DraftSignature::None, |id| self.get(SignatureId(id)))
    }

    /// The pictures of the signatures that `content` shows.
    pub(super) fn pictures_in(&self, content: &Fragment) -> Vec<EmbeddedPicture> {
        content
            .pictures()
            .iter()
            .filter_map(|source| match source {
                PictureSource::Inline(id) => self.pictures.get(id).cloned(),
                PictureSource::Remote(_) => None,
            })
            .collect()
    }

    /// The pictures of all signatures.
    pub(super) fn pictures(&self) -> Vec<EmbeddedPicture> {
        self.all
            .iter()
            .flat_map(|kept| self.pictures_in(&kept.content))
            .collect()
    }

    pub(super) fn view(&self, accounts: impl Iterator<Item = AccountId>) -> Signatures {
        Signatures {
            all: self
                .all
                .iter()
                .map(|kept| SignatureRow {
                    id: SignatureId(kept.id),
                    name: kept.name.clone(),
                    html: kept.content.for_editor(picture_name),
                    is_missing: kept.is_cut,
                })
                .collect(),
            choices: accounts
                .map(|account| {
                    let choice = self.choices.iter().find(|one| one.account == account);
                    AccountSignatures {
                        account,
                        for_new: choice.and_then(|one| one.for_new).map(SignatureId),
                        for_replies: choice.and_then(|one| one.for_answers).map(SignatureId),
                    }
                })
                .collect(),
        }
    }

    pub(super) async fn add(&mut self, store: &Store, name: &str) -> Result<(), StoreError> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        let row = store.add_signature(name.to_owned()).await?;
        self.all.push(Kept {
            id: row.id,
            name: row.name,
            position: row.position,
            content: Fragment::default(),
            is_cut: false,
            stored: None,
        });
        Ok(())
    }

    pub(super) async fn rename(
        &mut self,
        store: &Store,
        id: SignatureId,
        name: &str,
    ) -> Result<(), StoreError> {
        let name = name.trim();
        let Some(kept) = self.all.iter_mut().find(|kept| kept.id == id.0) else {
            return Ok(());
        };
        if name.is_empty() || kept.name == name {
            return Ok(());
        }
        let row = Signature {
            name: name.to_owned(),
            ..kept.row(&self.pictures)
        };
        store.write_signature(row).await?;
        name.clone_into(&mut kept.name);
        Ok(())
    }

    /// Takes what an editor holds. The outer error is the store's.
    pub(super) async fn change(
        &mut self,
        store: &Store,
        id: SignatureId,
        html: String,
    ) -> Result<Result<(), TextTooLong>, StoreError> {
        let read =
            tokio::task::spawn_blocking(move || Fragment::from_editor(&html, picture_source))
                .await
                .map_err(|_| StoreError::Interrupted)?;
        let content = match read {
            Ok(read) => read.fragment,
            Err(error) => return Ok(Err(error)),
        };
        let Some(kept) = self.all.iter_mut().find(|kept| kept.id == id.0) else {
            return Ok(Ok(()));
        };
        if kept.content == content {
            return Ok(Ok(()));
        }
        let row = Signature {
            html: whole(&content, &self.pictures),
            ..kept.row(&self.pictures)
        };
        store.write_signature(row).await?;
        kept.content = content;
        kept.stored = None;
        Ok(Ok(()))
    }

    pub(super) async fn remove(
        &mut self,
        store: &Store,
        id: SignatureId,
    ) -> Result<(), StoreError> {
        let Some(place) = self.all.iter().position(|kept| kept.id == id.0) else {
            return Ok(());
        };
        store.remove_signature(id.0).await?;
        let kept = self.all.remove(place);
        let choices = self.choices.clone();
        for choice in &mut self.choices {
            for chosen in [&mut choice.for_new, &mut choice.for_answers] {
                *chosen = chosen.filter(|chosen| *chosen != id.0);
            }
        }
        self.removed = Some((kept, choices));
        Ok(())
    }

    /// Brings back the one removed last, and that accounts start with it where nothing else was
    /// chosen meanwhile.
    pub(super) async fn undo_remove(&mut self, store: &Store) -> Result<(), StoreError> {
        let Some((kept, choices)) = &self.removed else {
            return Ok(());
        };
        store.write_signature(kept.row(&self.pictures)).await?;
        let (id, mut now) = (kept.id, self.choices.clone());
        for choice in &mut now {
            let Some(before) = choices.iter().find(|one| one.account == choice.account) else {
                continue;
            };
            if choice.for_new.is_none() && before.for_new == Some(id) {
                choice.for_new = before.for_new;
            }
            if choice.for_answers.is_none() && before.for_answers == Some(id) {
                choice.for_answers = before.for_answers;
            }
        }
        for (new, old) in now.iter().zip(&self.choices) {
            if new != old {
                store.choose_signatures(*new).await?;
            }
        }
        self.choices = now;
        if let Some((kept, _)) = self.removed.take() {
            self.all.push(kept);
            self.all.sort_by_key(|kept| (kept.position, kept.id));
        }
        Ok(())
    }

    pub(super) async fn choose(
        &mut self,
        store: &Store,
        account: AccountId,
        replies: bool,
        signature: Option<SignatureId>,
    ) -> Result<(), StoreError> {
        let chosen = signature
            .map(|id| id.0)
            .filter(|id| self.all.iter().any(|kept| kept.id == *id));
        let mut choice = self
            .choices
            .iter()
            .find(|one| one.account == account)
            .copied()
            .unwrap_or(SignatureChoice {
                account,
                for_new: None,
                for_answers: None,
            });
        if replies {
            choice.for_answers = chosen;
        } else {
            choice.for_new = chosen;
        }
        store.choose_signatures(choice).await?;
        self.choices.retain(|one| one.account != account);
        self.choices.push(choice);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of one pixel.
    const DOT: &[u8] =
        b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\
        \x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

    #[tokio::test]
    async fn a_signature_with_a_picture_is_read_as_it_was_written() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let mut shelf = Shelf::load(&store).await.unwrap();
        shelf.add(&store, "  ").await.unwrap();
        shelf.add(&store, " Work ").await.unwrap();
        let id = shelf.known()[0].0;
        assert_eq!(shelf.get(id), DraftSignature::None, "it says nothing yet");
        shelf.add_picture(EmbeddedPicture {
            content_id: "dot@example.com".into(),
            media_type: "image/gif".into(),
            bytes: DOT.to_vec(),
        });
        let name = picture_name(&PictureSource::Inline("dot@example.com".into()));
        let html = format!("<p>Mara <b>Weber</b></p><p><img src=\"{name}\" width=\"1\"></p>");
        shelf.change(&store, id, html).await.unwrap().unwrap();
        shelf.rename(&store, id, "").await.unwrap();
        shelf.rename(&store, id, "Office").await.unwrap();

        let again = Shelf::load(&store).await.unwrap();
        let view = again.view(std::iter::empty());
        assert_eq!((view.all.len(), view.all[0].name.as_str()), (1, "Office"));
        assert_eq!(again.known()[0].1.text(), shelf.known()[0].1.text());
        assert_eq!(again.pictures().len(), 1);
        assert_eq!(again.pictures()[0].bytes, DOT);
    }

    /// Longer than an editor gets, with its last word at the end.
    fn long() -> String {
        format!("<p>Mara</p><p>{}</p><p>Weber</p>", "a".repeat(33 << 20))
    }

    #[tokio::test]
    async fn a_signature_that_is_too_long_stays_whole_until_it_is_changed() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let id = store.add_signature("Work".to_owned()).await.unwrap().id;
        let row = Signature {
            id,
            name: "Work".to_owned(),
            html: long(),
            position: 0,
        };
        store.write_signature(row).await.unwrap();
        let id = SignatureId(id);
        let mut shelf = Shelf::load(&store).await.unwrap();
        // A new name and an undone deletion write the row again.
        shelf.rename(&store, id, "Office").await.unwrap();
        shelf.remove(&store, id).await.unwrap();
        shelf.undo_remove(&store).await.unwrap();
        let kept = store.signatures().await.unwrap().0;
        assert_eq!(kept[0].name, "Office");
        assert!(kept[0].html == long(), "it was cut short");
        let missing = |shelf: &Shelf| shelf.view(std::iter::empty()).all[0].is_missing;
        assert!(missing(&shelf));

        // What the user makes of it is all there is from then on, and what is missing does not come back.
        let mine = "<p>Mara Weber</p>".to_owned();
        shelf.change(&store, id, mine).await.unwrap().unwrap();
        shelf.rename(&store, id, "Desk").await.unwrap();
        assert!(missing(&shelf));
        let again = Shelf::load(&store).await.unwrap();
        assert_eq!(again.known()[0].1.text().trim(), "Mara Weber");
        assert!(!missing(&again));
    }
}
