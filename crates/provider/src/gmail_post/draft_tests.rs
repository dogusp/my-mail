use super::*;

/// A readable draft, to nobody yet.
fn text(name: &str, words: &str) -> GmailText {
    let mut bytes = raw(name, "", "Lunch");
    bytes.extend_from_slice(words.as_bytes());
    GmailText {
        internet_id: named(name),
        bytes: bytes.into(),
    }
}

fn named(name: &str) -> InternetId {
    InternetId::new(&format!("{name}@example.com")).unwrap()
}

const LONG: Duration = Duration::from_mins(10);

impl Bench {
    async fn save_within(
        &self,
        text: &GmailText,
        ours: &[InternetId],
        patience: Duration,
    ) -> Result<GmailSaved, GmailPostError> {
        let so_far = self.disk.read();
        let note = |at: AtGmail| ready(self.disk.write(&at));
        let saved = self
            .post
            .save(text, None, so_far.as_ref(), ours, patience, note)
            .await?;
        if let GmailSaved::There { at, .. } = &saved {
            self.disk.write(at).unwrap();
        }
        Ok(saved)
    }

    async fn save(&self, text: &GmailText) -> Result<GmailSaved, GmailPostError> {
        let ours = std::slice::from_ref(&text.internet_id);
        self.save_within(text, ours, LONG).await
    }

    /// The only draft, as it is there.
    fn only(&self) -> String {
        let drafts = self.gmail.drafts();
        assert_eq!(drafts.len(), 1, "one draft");
        let message = self.gmail.message(&drafts[0].1).unwrap();
        String::from_utf8(message.raw).unwrap()
    }
}

#[tokio::test]
async fn each_version_takes_the_place_of_the_one_before() {
    let bench = Bench::new().await;
    for name in ["one", "two", "three"] {
        let saved = bench.save(&text(name, name)).await.unwrap();
        let GmailSaved::There { message, .. } = saved else {
            panic!("it is not there");
        };
        assert_eq!(message.as_str(), bench.gmail.drafts()[0].1.as_str());
        assert!(bench.only().ends_with(name));
    }
    assert_eq!((bench.count(CREATE), bench.count(UPDATE)), (1, 2));
}

/// Whatever is lost, there is one draft in the end.
#[tokio::test]
async fn an_answer_that_is_lost_makes_no_second_draft() {
    for fault in [Fault::LostAnswer, Fault::LostRequest] {
        let bench = Bench::new().await;
        bench.gmail.fail(PIECE, 1, fault.clone());
        let (one, two) = (text("one", "one"), text("two", "two"));
        let ours = [named("one"), named("two")];
        let first = bench.save(&one).await;
        let is_there = matches!(first, Ok(GmailSaved::There { .. }));
        if !is_there {
            // It can still come: nothing is made beside it, and after that time it is.
            let next = bench.save_within(&two, &ours, LONG).await.unwrap();
            if bench.gmail.drafts().is_empty() {
                assert_eq!(next, GmailSaved::NotYet, "{fault:?}");
            }
        }
        let next = bench.save_within(&two, &ours, Duration::ZERO).await;
        assert!(matches!(next.unwrap(), GmailSaved::There { .. }));
        assert!(bench.only().ends_with("two"), "{fault:?}");
    }
}

/// my-mail did not hear that its version is there. By the next one that is known by its name, and nobody else's is.
#[tokio::test]
async fn a_version_of_ours_nobody_heard_of_is_still_ours() {
    let bench = Bench::new().await;
    let _ = bench.save(&text("one", "one")).await.unwrap();
    let before = bench.disk.read().unwrap();
    let _ = bench.save(&text("two", "two")).await.unwrap();
    bench.disk.write(&before).unwrap();
    let ours = [named("one"), named("two")];
    let stands = bench.post.saved(&before, &ours).await.unwrap();
    assert!(matches!(
        stands,
        GmailStands::Ours { turned: Some(name), .. } if name == named("two")
    ));
    let strange = bench.post.saved(&before, &ours[..1]).await.unwrap();
    assert!(matches!(strange, GmailStands::Changed { .. }));
    let kept = bench.save(&text("three", "three")).await;
    assert!(matches!(kept, Err(GmailPostError::ChangedElsewhere)));
    assert!(bench.only().ends_with("two"));
    let saved = bench
        .save_within(&text("three", "three"), &ours, LONG)
        .await;
    assert!(matches!(saved.unwrap(), GmailSaved::There { .. }));
    assert!(bench.only().ends_with("three"));
}

#[tokio::test]
async fn what_another_device_wrote_stays() {
    let bench = Bench::new().await;
    let _ = bench.save(&text("one", "one")).await.unwrap();
    let at = bench.disk.read().unwrap();
    bench.change_elsewhere(raw("theirs", "", "Dinner")).await;
    let ours = [named("one"), named("two")];
    let saved = bench.save_within(&text("two", "two"), &ours, LONG).await;
    assert!(matches!(saved, Err(GmailPostError::ChangedElsewhere)));
    let stands = bench.post.saved(&at, &ours).await.unwrap();
    let message = bench.gmail.drafts()[0].1.as_str().parse().unwrap();
    assert_eq!(stands, GmailStands::Changed { message });
    let taken = bench.post.discard_saved(&at, &ours).await.unwrap();
    assert!(matches!(taken, GmailTakenBack::Kept { subject } if subject.as_str() == "Dinner"));
    assert!(bench.only().contains("theirs"));
    // Until the user wants it gone.
    let message = bench.gmail.drafts()[0].1.as_str().parse().unwrap();
    let gone = bench.post.delete_version(&message).await.unwrap();
    assert_eq!(gone, GmailTakenBack::Deleted);
    assert_eq!(bench.gmail.drafts().len(), 0);
    let gone = bench.post.delete_version(&message).await.unwrap();
    assert_eq!(gone, GmailTakenBack::Gone);
}

#[tokio::test]
async fn one_that_is_gone_is_said_to_be_and_not_made_again() {
    let bench = Bench::new().await;
    let _ = bench.save(&text("one", "one")).await.unwrap();
    let at = bench.disk.read().unwrap();
    let there = bench.gmail.drafts()[0].1.clone();
    bench.gmail.delete(&there);
    let saved = bench.save(&text("two", "two")).await;
    assert!(matches!(saved, Err(GmailPostError::Gone)));
    let ours = [named("one")];
    let stands = bench.post.saved(&at, &ours).await.unwrap();
    assert_eq!(stands, GmailStands::Gone);
    let taken = bench.post.discard_saved(&at, &ours).await.unwrap();
    assert_eq!(taken, GmailTakenBack::Gone);
    assert_eq!(bench.gmail.drafts().len(), 0);
}

/// Thrown away, it goes, also when the last version is one nobody heard of.
#[tokio::test]
async fn a_draft_that_is_thrown_away_goes() {
    let bench = Bench::new().await;
    let _ = bench.save(&text("one", "one")).await.unwrap();
    let before = bench.disk.read().unwrap();
    let _ = bench.save(&text("two", "two")).await.unwrap();
    let ours = [named("one"), named("two")];
    let taken = bench.post.discard_saved(&before, &ours).await.unwrap();
    assert_eq!(taken, GmailTakenBack::Deleted);
    assert_eq!(bench.gmail.drafts().len(), 0);
}

#[tokio::test]
async fn nothing_is_asked_for_that_cannot_be_written_down() {
    let mut bench = Bench::new().await;
    bench.disk.is_full = true;
    let saved = bench.save(&text("one", "one")).await;
    assert!(matches!(saved, Err(GmailPostError::NotMarked(_))));
    assert_eq!(bench.gmail.drafts().len(), 0);
}

#[tokio::test]
async fn a_draft_is_found_by_its_message() {
    let bench = Bench::new().await;
    let _ = bench.save(&text("one", "one")).await.unwrap();
    let (number, message) = bench.gmail.drafts().remove(0);
    let message = message.as_str().parse().unwrap();
    let at = bench.post.draft_of(&message).await.unwrap().unwrap();
    assert_eq!(at.draft_id(), Some(number.as_str()));
    let nothing = bench.post.draft_of(&"none".parse().unwrap()).await;
    assert_eq!(nothing.unwrap(), None);
}
