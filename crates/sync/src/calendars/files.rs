//! Where the files are that go with a change of an event: the provider is given places, and the store knows them.

use my_mail_model::{EventCall, EventWork};
use my_mail_provider::calendar::EventCopies;
use my_mail_store::Store;

/// The copies `call` names. One the store does not have is left out, which the provider refuses before it sends anything.
pub(super) async fn copies(store: &Store, call: &EventCall) -> EventCopies {
    let wish = match &call.work {
        EventWork::Create { draft, .. } => &draft.says,
        EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => wish,
        EventWork::Answer { .. }
        | EventWork::Delete { .. }
        | EventWork::End { .. }
        | EventWork::Take { .. } => {
            return EventCopies::new();
        }
    };
    let files = wish.files.iter().flat_map(|files| &files.add);
    let names: Vec<String> = files.map(|file| file.copy.clone()).collect();
    if names.is_empty() {
        return EventCopies::new();
    }
    let store = store.clone();
    let found = tokio::task::spawn_blocking(move || {
        let places = names.into_iter().filter_map(|name| {
            let place = store.draft_file_place(&name);
            Some((name, place.ok()?))
        });
        places.collect()
    });
    found.await.unwrap_or_default()
}
