use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use tokio::sync::Notify;

use super::*;
use crate::error::Error;
use crate::reads::Source;
use crate::testing::{Attempt, NOWHERE, Setup, approval, folder, http_server, visit};

const ACCEPTED: ExtrasChoice = ExtrasChoice::Accepted;

#[tokio::test]
async fn connects_only_after_the_user_accepted() {
    for (choice, saved, status) in [
        (ExtrasChoice::Declined, Some("saved"), Status::Declined),
        (ExtrasChoice::NotAsked, Some("saved"), Status::NeedsApproval),
        (ACCEPTED, None, Status::NeedsApproval),
    ] {
        let setup = Setup::new(choice, saved);
        setup.extras.set_account(Some("me"));
        setup.wait_for(status).await;

        assert_eq!(setup.connections(), 0);
        let error = setup.extras.friends().await.unwrap_err();
        assert!(matches!(error, Error::NotAvailable));
    }
}

#[tokio::test]
async fn a_saved_approval_connects_once_signed_in() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    setup.wait_for(Status::SignedOut).await;

    setup.extras.set_account(Some("Me"));
    setup.wait_for(Status::Ready).await;

    let connections = setup.fake.connections.lock().unwrap();
    assert!(matches!(&connections[0].1, Login::Saved(saved) if saved == "saved"));
}

#[tokio::test]
async fn accepting_asks_in_the_browser_and_keeps_the_credential() {
    let (accounts, _request) = http_server("200 OK", "", r#"{"access_token":"t"}"#).await;
    let setup = Setup::in_folder(folder(), ExtrasChoice::NotAsked, None, approval(accounts));
    setup.extras.set_account(Some("me"));

    setup
        .extras
        .accept(|url| {
            visit(url);
            Ok(())
        })
        .await
        .unwrap();
    setup.wait_for(Status::Ready).await;

    assert!(matches!(&setup.fake.connections.lock().unwrap()[0].1, Login::Token(t) if t == "t"));
    assert_eq!(setup.secrets.load().unwrap().as_deref(), Some("reusable"));
    assert_eq!(*setup.choices.saved.lock().unwrap(), [ACCEPTED]);
}

#[tokio::test]
async fn an_approval_can_be_cancelled() {
    let setup = Setup::new(ExtrasChoice::NotAsked, None);
    setup.extras.set_account(Some("me"));
    let (opened, is_open) = tokio::sync::oneshot::channel();

    let (accepted, ()) = tokio::join!(
        setup.extras.accept(|_| {
            opened.send(()).unwrap();
            Ok(())
        }),
        async {
            is_open.await.unwrap();
            setup.wait_for(Status::Approving).await;
            assert!(setup.choices.saved.lock().unwrap().is_empty());
            setup.extras.cancel();
        }
    );

    assert_eq!(accepted.unwrap_err().kind, ErrorKind::NotSignedIn);
    setup.wait_for(Status::NeedsApproval).await;
    assert!(setup.choices.saved.lock().unwrap().is_empty());
}

#[tokio::test]
async fn another_account_is_refused_and_forgotten() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    setup
        .fake
        .attempts
        .lock()
        .unwrap()
        .push_back(Attempt::As("someone-else"));

    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Failed(Failure::WrongAccount)).await;

    assert_eq!(setup.secrets.load().unwrap(), None);
    assert!(setup.fake.closed.load(Ordering::Relaxed));
    assert!(setup.extras.connected().is_none());
    assert!(!Mark::path(&setup.folder).exists());
}

#[tokio::test]
async fn a_mark_left_behind_waits_for_a_retry() {
    let folder = folder();
    std::fs::write(Mark::path(&folder), "").unwrap();
    let setup = Setup::in_folder(folder, ACCEPTED, Some("saved"), approval(NOWHERE.into()));

    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Failed(Failure::Unfinished)).await;
    assert_eq!(setup.connections(), 0);

    setup.extras.retry();
    setup.wait_for(Status::Ready).await;
}

#[tokio::test(start_paused = true)]
async fn the_mark_stays_until_the_account_is_known() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    setup.fake.premium.store(false, Ordering::Relaxed);
    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Ready).await;
    let mark = Mark::path(&setup.folder);
    assert!(mark.exists());

    setup.fake.premium.store(true, Ordering::Relaxed);
    tokio::time::sleep(CHECK_EVERY * 2).await;

    assert!(!mark.exists());
}

#[tokio::test]
async fn shutting_down_closes_the_session_and_leaves_no_mark() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    setup.fake.premium.store(false, Ordering::Relaxed);
    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Ready).await;

    setup.extras.shutdown().await;

    assert!(setup.fake.closed.load(Ordering::Relaxed));
    assert!(!Mark::path(&setup.folder).exists());
}

#[tokio::test(start_paused = true)]
async fn reconnects_after_losing_the_connection() {
    let setup = Setup::ready(|_| Err(Error::NotFound)).await;

    setup.fake.closed.store(true, Ordering::Relaxed);
    setup.wait_for(Status::Connecting).await;
    setup.wait_for(Status::Ready).await;

    assert_eq!(setup.connections(), 2);
}

#[tokio::test(start_paused = true)]
async fn waits_longer_after_each_failure() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    let failures = (0..3).map(|_| Attempt::Fail(ConnectError::Network));
    setup.fake.attempts.lock().unwrap().extend(failures);

    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Failed(Failure::Network)).await;
    assert!(!Mark::path(&setup.folder).exists());
    setup.wait_for(Status::Ready).await;

    let times: Vec<_> = {
        let connections = setup.fake.connections.lock().unwrap();
        connections.iter().map(|(at, _)| *at).collect()
    };
    let waits: Vec<u64> = times
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs())
        .collect();
    assert_eq!(waits, [2, 4, 8]);
}

#[tokio::test]
async fn a_refused_credential_asks_again() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    let refused = Attempt::Fail(ConnectError::Refused);
    setup.fake.attempts.lock().unwrap().push_back(refused);

    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::NeedsApproval).await;

    assert_eq!(setup.secrets.load().unwrap(), None);
}

#[tokio::test]
async fn turning_it_down_closes_the_session() {
    let setup = Setup::ready(|_| Err(Error::NotFound)).await;

    setup.extras.decline().await.unwrap();
    setup.wait_for(Status::Declined).await;

    assert!(setup.fake.closed.load(Ordering::Relaxed));
    assert_eq!(setup.secrets.load().unwrap(), None);
    assert_eq!(
        *setup.choices.saved.lock().unwrap(),
        [ExtrasChoice::Declined]
    );
    let error = setup.extras.friends().await.unwrap_err();
    assert!(matches!(error, Error::NotAvailable));
}

#[tokio::test]
async fn signing_out_clears_the_choice() {
    let setup = Setup::ready(|_| Err(Error::NotFound)).await;

    setup.extras.sign_out().await.unwrap();
    setup.wait_for(Status::NeedsApproval).await;

    assert!(setup.fake.closed.load(Ordering::Relaxed));
    assert_eq!(setup.secrets.load().unwrap(), None);
    assert_eq!(
        *setup.choices.saved.lock().unwrap(),
        [ExtrasChoice::NotAsked]
    );
}

/// Waits long enough for the other tasks to get as far as they can.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(50)).await;
}

fn hold_next_save_of_choice(setup: &Setup) -> Arc<Notify> {
    let gate = Arc::new(Notify::new());
    *setup.choices.gate.lock().unwrap() = Some(Arc::clone(&gate));
    gate
}

#[tokio::test]
async fn a_finished_approval_cannot_undo_a_later_choice() {
    let setup = Setup::new(ExtrasChoice::NotAsked, None);
    let shared = &setup.extras.shared;
    let first = shared.begin_approval();
    let second = shared.begin_approval();
    assert!(!shared.finish_approval(first, Some("old".into())));

    setup.extras.decline().await.unwrap();

    assert!(!shared.finish_approval(second, Some("new".into())));
    let wanted = shared.wanted.borrow();
    assert_eq!(wanted.choice, ExtrasChoice::Declined);
    assert!(!wanted.approving);
    assert_eq!(wanted.token, None);
}

#[tokio::test]
async fn a_slow_accept_does_not_overwrite_a_newer_decline() {
    let (accounts, _request) = http_server("200 OK", "", r#"{"access_token":"t"}"#).await;
    let setup = Setup::in_folder(folder(), ExtrasChoice::NotAsked, None, approval(accounts));
    let gate = hold_next_save_of_choice(&setup);

    let (accepted, declined) = tokio::join!(
        setup.extras.accept(|url| {
            visit(url);
            Ok(())
        }),
        async {
            // The gate is taken once accepting has started to save.
            while setup.choices.gate.lock().unwrap().is_some() {
                settle().await;
            }
            let (declined, ()) = tokio::join!(setup.extras.decline(), async {
                settle().await;
                gate.notify_one();
            });
            declined
        }
    );
    accepted.unwrap();
    declined.unwrap();
    setup.wait_for(Status::Declined).await;

    let saved = setup.choices.saved.lock().unwrap();
    assert_eq!(*saved, [ACCEPTED, ExtrasChoice::Declined]);
}

#[tokio::test]
async fn a_slow_decline_does_not_overwrite_a_newer_accept() {
    let (accounts, _request) = http_server("200 OK", "", r#"{"access_token":"t"}"#).await;
    let setup = Setup::in_folder(folder(), ExtrasChoice::NotAsked, None, approval(accounts));
    setup.extras.set_account(Some("me"));
    let gate = hold_next_save_of_choice(&setup);

    let (declined, accepted, ()) = tokio::join!(
        setup.extras.decline(),
        setup.extras.accept(|url| {
            visit(url);
            Ok(())
        }),
        async {
            settle().await;
            gate.notify_one();
        }
    );
    declined.unwrap();
    accepted.unwrap();
    setup.wait_for(Status::Ready).await;

    let saved = setup.choices.saved.lock().unwrap();
    assert_eq!(saved.last(), Some(&ACCEPTED));
    assert_eq!(setup.secrets.load().unwrap().as_deref(), Some("reusable"));
}

#[tokio::test]
async fn a_slow_save_of_the_credential_does_not_survive_declining() {
    let setup = Setup::new(ACCEPTED, Some("saved"));
    let (release, gate) = mpsc::channel();
    *setup.secrets.gate.lock().unwrap() = Some(gate);
    setup.extras.set_account(Some("me"));
    while !setup.secrets.saving.load(Ordering::Relaxed) {
        settle().await;
    }

    let (declined, ()) = tokio::join!(setup.extras.decline(), async {
        settle().await;
        release.send(()).unwrap();
    });
    declined.unwrap();

    assert_eq!(setup.secrets.load().unwrap(), None);
}

#[tokio::test]
async fn declining_counts_even_if_the_credential_cannot_be_removed() {
    let setup = Setup::ready(|_| Err(Error::NotFound)).await;
    setup.secrets.delete_fails.store(true, Ordering::Relaxed);

    setup.extras.decline().await.unwrap_err();

    setup.wait_for(Status::Declined).await;
    let saved = setup.choices.saved.lock().unwrap();
    assert_eq!(*saved, [ExtrasChoice::Declined]);
}

#[tokio::test]
async fn the_credential_is_removed_even_if_the_choice_cannot_be_saved() {
    let setup = Setup::ready(|_| Err(Error::NotFound)).await;
    setup.choices.fails.store(true, Ordering::Relaxed);

    setup.extras.decline().await.unwrap_err();

    assert_eq!(setup.secrets.load().unwrap(), None);
}

#[tokio::test]
async fn an_unfinished_first_approval_is_reported() {
    let folder = folder();
    std::fs::write(Mark::path(&folder), "").unwrap();
    let setup = Setup::in_folder(folder, ACCEPTED, None, approval(NOWHERE.into()));

    setup.extras.set_account(Some("me"));
    setup.wait_for(Status::Failed(Failure::Unfinished)).await;

    setup.extras.retry();
    setup.wait_for(Status::NeedsApproval).await;
}

#[tokio::test]
async fn shutting_down_cancels_the_approval() {
    let setup = Setup::new(ExtrasChoice::NotAsked, None);
    let (opened, is_open) = tokio::sync::oneshot::channel();

    let (accepted, ()) = tokio::join!(
        setup.extras.accept(|_| {
            opened.send(()).unwrap();
            Ok(())
        }),
        async {
            is_open.await.unwrap();
            setup.extras.shutdown().await;
        }
    );

    assert!(accepted.unwrap_err().message.contains("cancelled"));
}
