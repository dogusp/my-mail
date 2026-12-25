//! Whom the user lets vouch for others: only whom he said, and nobody he took it back from.

use super::super::companies::id_of;
use super::restored::{files, lay};
use super::*;

/// Puts another certificate in the place of every one, as nothing here ever does.
async fn put(store: &KeyStore, certificate: Vec<u8>) {
    let put = store.call(move |connection, path| {
        let db = Db::new(connection, path);
        db.run(
            "UPDATE trusted_companies SET certificate = ?1",
            [certificate],
        )
    });
    assert_eq!(put.await.unwrap(), 1);
}

async fn trusted(store: &KeyStore) -> Vec<(Vec<u8>, Timestamp)> {
    let all = store.trusted_companies().await.unwrap();
    assert!(all.iter().all(|one| one.id == id_of(&one.certificate)));
    let all = all.into_iter().map(|one| (one.certificate, one.since));
    all.collect()
}

/// It comes, goes and comes back as it was, and stays over a start.
#[tokio::test]
async fn a_company_is_trusted_until_it_is_taken_back() {
    let mut world = World::new().await;
    let [first, second] = [certificate(1), certificate(2)];
    let id = world.store.trust_company(second.clone(), at(9)).await;
    assert_eq!(id.unwrap(), id_of(&second));
    world
        .store
        .trust_company(first.clone(), at(5))
        .await
        .unwrap();
    world.die().await;
    let both = [(first.clone(), at(5)), (second.clone(), at(9))];
    assert_eq!(trusted(&world.store).await, both);

    let taken_back = world.store.distrust_company(id_of(&first));
    taken_back.await.unwrap();
    world.die().await;
    assert_eq!(trusted(&world.store).await, both[1..]);
    // Of the one that went only its hash is left, in both files.
    let bytes = files(&mut world).await;
    for file in [&bytes.main, &bytes.copy] {
        let is_in = |one: &Vec<u8>| file.windows(one.len()).any(|part| part == one);
        assert!(is_in(&second) && !is_in(&first));
    }

    world.store.trust_company(first, at(5)).await.unwrap();
    assert_eq!(trusted(&world.store).await, both);
    assert!(world.is_copy_right().await);
}

#[tokio::test]
async fn only_a_certificate_can_be_trusted() {
    let world = World::new().await;
    let mut two = certificate(1);
    two.extend(certificate(2));
    for wrong in [Vec::new(), b"a company".to_vec(), two] {
        let refused = world.store.trust_company(wrong, at(1)).await;
        assert!(matches!(refused, Err(StoreError::KeyUnfit)), "{refused:?}");
    }
    // Nothing is noted of one that never was.
    let nobody = id_of(&certificate(1));
    world.store.distrust_company(nobody).await.unwrap();
    let rows = world.store.call(|connection, path| {
        Db::new(connection, path).count("SELECT count(*) FROM trusted_companies", [])
    });
    assert_eq!(rows.await.unwrap(), 0);
}

/// What can't be read is trusted no more; where the copy still has it, it comes back.
#[tokio::test]
async fn a_damaged_one_is_not_trusted() {
    let mut world = World::new().await;
    let company = certificate(1);
    world
        .store
        .trust_company(company.clone(), at(5))
        .await
        .unwrap();
    // Another certificate in its place, which the user never saw.
    put(&world.store, certificate(2)).await;
    assert_eq!(trusted(&world.store).await, []);
    world.die().await;
    assert_eq!(trusted(&world.store).await, [(company.clone(), at(5))]);

    put(&world.store, certificate(2)).await;
    world
        .store
        .trust_company(company.clone(), at(6))
        .await
        .unwrap();
    assert_eq!(trusted(&world.store).await, [(company, at(6))]);
}

/// An older file doesn't bring back whom the user took it from.
#[tokio::test]
async fn an_older_file_trusts_nobody_again() {
    let mut world = World::new().await;
    let company = certificate(1);
    let id = world.store.trust_company(company, at(5)).await.unwrap();
    let older = files(&mut world).await;
    world.store.distrust_company(id).await.unwrap();
    let newer = files(&mut world).await;
    for (main, copy) in [(&older.main, &newer.copy), (&newer.main, &older.copy)] {
        let folder = lay(&mut world, main, copy).await;
        world.store = KeyStore::open_in(&folder).await.unwrap();
        assert_eq!(trusted(&world.store).await, []);
    }
}
