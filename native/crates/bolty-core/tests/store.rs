use bolty_core::store::{Db, meta, threads};
use bolty_model::actions::ThreadAction;
use bolty_model::search::SearchQuery;
use bolty_model::{Account, Label, Message, ThreadSummary};

fn account(id: &str) -> Account {
    Account {
        id: id.into(),
        email: format!("{id}@x.com"),
        display_name: id.into(),
        avatar_url: None,
        scopes: vec![],
        last_active_at: 0,
        connected_at: 0,
    }
}

fn thread(
    account: &str,
    id: &str,
    at: i64,
    labels: &[&str],
    subject: &str,
    body: &str,
) -> (ThreadSummary, Vec<Message>) {
    let labels: Vec<String> = labels.iter().map(|s| s.to_string()).collect();
    let message = Message {
        id: format!("{id}-m"),
        thread_id: id.into(),
        account_id: account.into(),
        from_parts: bolty_model::snippets::parse_recipient("Alice Smith <alice@example.com>"),
        from: "Alice Smith <alice@example.com>".into(),
        to: vec!["bob@example.com".into()],
        cc: vec![],
        bcc: vec![],
        reply_to: vec![],
        subject: subject.into(),
        snippet: body.chars().take(40).collect(),
        body_html: format!("<p>{body}</p>"),
        body_text: body.into(),
        has_html: true,
        received_at: at,
        unread: labels.iter().any(|l| l == "UNREAD"),
        label_ids: labels.clone(),
        attachments: vec![],
        message_id_header: None,
        in_reply_to: None,
        references: None,
    };
    let summary =
        bolty_model::gmail::summarize_thread(account, id, std::slice::from_ref(&message), 0);
    (summary, vec![message])
}

fn seed() -> std::sync::Arc<Db> {
    let db = Db::open_in_memory().unwrap();
    db.write_blocking(|tx| {
        meta::upsert_account(tx, &account("a"))?;
        meta::upsert_account(tx, &account("b"))?;
        for (acct, id, at, labels, subject, body) in [
            (
                "a",
                "t1",
                100,
                vec!["INBOX", "UNREAD"],
                "Quarterly report",
                "numbers attached",
            ),
            (
                "b",
                "t2",
                200,
                vec!["INBOX", "IMPORTANT"],
                "Lunch tomorrow",
                "pizza or sushi",
            ),
            (
                "a",
                "t3",
                300,
                vec!["INBOX", "Label_1"],
                "Invoice 42",
                "please pay",
            ),
            ("b", "t4", 400, vec!["SENT"], "Re: Lunch", "sushi it is"),
            ("a", "t5", 500, vec!["SPAM"], "Win money", "click here"),
        ] {
            let (t, m) = thread(acct, id, at, &labels, subject, body);
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        meta::replace_labels(
            tx,
            "a",
            &[Label {
                id: "Label_1".into(),
                account_id: "a".into(),
                name: "Finance".into(),
                system: false,
                color: None,
            }],
        )?;
        meta::replace_labels(
            tx,
            "b",
            &[Label {
                id: "Label_9".into(),
                account_id: "b".into(),
                name: "finance".into(),
                system: false,
                color: None,
            }],
        )?;
        Ok(())
    })
    .unwrap();
    db
}

fn list(
    db: &Db,
    mailbox: &str,
    search: Option<&str>,
    limit: u32,
    cursor: Option<bolty_model::ThreadCursor>,
) -> bolty_model::ThreadPage {
    db.read_blocking(|c| {
        threads::list_threads(
            c,
            &threads::ListQuery {
                mailbox: mailbox.into(),
                search: search.map(SearchQuery::parse),
                limit,
                cursor,
                now: 1_000,
                ..Default::default()
            },
        )
    })
    .unwrap()
}

fn ids(page: &bolty_model::ThreadPage) -> Vec<&str> {
    page.threads.iter().map(|t| t.id.as_str()).collect()
}

#[test]
fn unified_inbox_pages_newest_first_across_accounts() {
    let db = seed();
    let first = list(&db, "inbox", None, 2, None);
    assert_eq!(ids(&first), ["t3", "t2"]);
    let second = list(&db, "inbox", None, 2, first.next_cursor.clone());
    assert_eq!(ids(&second), ["t1"]);
    assert!(second.next_cursor.is_none());
    assert_eq!(ids(&list(&db, "spam", None, 10, None)), ["t5"]);
}

#[test]
fn rows_carry_their_user_labels_only() {
    let db = seed();
    let page = list(&db, "inbox", None, 10, None);
    let labels = |id: &str| {
        page.threads
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .labels
            .clone()
    };
    assert_eq!(
        labels("t3"),
        // The account's first label takes the palette's first colour.
        [bolty_model::ThreadLabel {
            name: "Finance".into(),
            color: Some(bolty_model::label_colors::LABEL_COLORS[0].into())
        }]
    );
    assert!(labels("t2").is_empty(), "system labels aren't chips");
}

#[test]
fn thread_with_a_trashed_message_stays_in_the_inbox() {
    let db = seed();
    db.write_blocking(|tx| {
        let (_, mut messages) = thread("a", "t6", 600, &["TRASH"], "Doc comments", "old");
        let (_, newer) = thread("a", "t6", 700, &["INBOX", "UNREAD"], "Doc comments", "new");
        messages[0].id = "t6-old".into();
        messages.extend(newer);
        let summary = bolty_model::gmail::summarize_thread("a", "t6", &messages, 0);
        threads::upsert_thread(tx, &summary, &messages, 1_000)
    })
    .unwrap();
    assert_eq!(
        ids(&list(&db, "inbox", None, 10, None)),
        ["t6", "t3", "t2", "t1"]
    );
    assert_eq!(ids(&list(&db, "trash", None, 10, None)), ["t6"]);
}

#[test]
fn views_hide_trashed_mail_but_keep_partly_trashed_threads() {
    let db = seed();
    let put = |id: &str, at: i64, parts: &[&[&str]]| {
        let mut messages = Vec::new();
        for (n, labels) in parts.iter().enumerate() {
            let (_, mut m) = thread("a", id, at + n as i64, labels, "Subject", "body");
            m[0].id = format!("{id}-{n}");
            messages.extend(m);
        }
        let summary = bolty_model::gmail::summarize_thread("a", id, &messages, 0);
        db.write_blocking(|tx| threads::upsert_thread(tx, &summary, &messages, 1_000))
            .unwrap();
    };
    put("gone", 610, &[&["SENT", "STARRED", "Label_1", "TRASH"]]);
    put("junk", 620, &[&["SENT", "STARRED", "Label_1", "SPAM"]]);
    put(
        "partly",
        630,
        &[
            &["SENT", "Label_1", "TRASH"],
            &["SENT", "STARRED", "Label_1"],
        ],
    );
    put("reply_gone", 640, &[&["SENT", "STARRED", "TRASH"], &[]]);

    let ids_in = |mailbox: &str| -> Vec<String> {
        ids(&list(&db, mailbox, None, 20, None))
            .into_iter()
            .map(String::from)
            .collect()
    };
    assert_eq!(ids_in("sent"), ["partly", "t4"]);
    assert_eq!(ids_in("starred"), ["partly"]);
    assert_eq!(ids_in("label:Finance"), ["partly", "t3"]);
    assert_eq!(ids_in("Label_1"), ["partly", "t3"]);
    assert_eq!(ids_in("archive"), ["reply_gone", "partly", "t4"]);
    assert_eq!(
        ids_in("all"),
        ["reply_gone", "partly", "t4", "t3", "t2", "t1"]
    );
    assert_eq!(ids_in("trash"), ["reply_gone", "partly", "gone"]);

    // Trashing and restoring here moves the thread at once, before Gmail answers.
    let act = |action: ThreadAction, id: &str| {
        db.write_blocking(|tx| {
            threads::apply_local_mutation(
                tx,
                "b",
                &["t4".to_string()],
                id,
                &action.local_change(),
                None,
                1_000,
            )
        })
        .unwrap();
    };
    db.write_blocking(|tx| threads::set_snoozed_until(tx, "b", "t4", Some(9_000)))
        .unwrap();
    assert_eq!(ids_in("snoozed"), ["t4"]);
    act(ThreadAction::Trash, "m1");
    assert_eq!(ids_in("sent"), ["partly"]);
    assert!(ids_in("snoozed").is_empty());
    act(ThreadAction::Restore, "m2");
    assert_eq!(ids_in("sent"), ["partly", "t4"]);
}

#[test]
fn corrupt_database_is_emptied_on_open() {
    let dir = std::env::temp_dir().join(format!("bolty-corrupt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.db");
    let db = Db::open(&path).unwrap();
    db.write_blocking(|tx| meta::upsert_account(tx, &account("a")))
        .unwrap();
    drop(db);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA journal_mode = DELETE").unwrap();
    drop(conn);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[100..4096].fill(0xA5);
    std::fs::write(&path, bytes).unwrap();

    let db = Db::open(&path).unwrap();
    let accounts = db.read_blocking(|c| meta::list_accounts(c, 0)).unwrap();
    assert!(accounts.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn reader_opens_unread_and_newest_and_notes_trashed() {
    let db = seed();
    let detail = db
        .write_blocking(|tx| {
            let mut messages = Vec::new();
            for (n, labels) in [
                vec!["TRASH"],
                vec!["INBOX"],
                vec!["INBOX", "UNREAD"],
                vec!["INBOX"],
            ]
            .into_iter()
            .enumerate()
            {
                let (_, mut m) = thread("a", "t7", 700 + n as i64, &labels, "Long", "body");
                m[0].id = format!("m{n}");
                messages.extend(m);
            }
            let summary = bolty_model::gmail::summarize_thread("a", "t7", &messages, 0);
            threads::upsert_thread(tx, &summary, &messages, 1_000)?;
            threads::get_thread(tx, "a", "t7")
        })
        .unwrap()
        .unwrap();
    assert_eq!(detail.open_message_ids, ["m2", "m3"]);
    assert_eq!(detail.trashed_message_ids, ["m0"]);
    assert_eq!(detail.header_lines[0], "Alice Smith to Bob");
}

#[test]
fn search_uses_fts_prefixes_and_operators() {
    let db = seed();
    assert_eq!(ids(&list(&db, "all", Some("sush"), 10, None)), ["t4", "t2"]);
    assert_eq!(
        ids(&list(&db, "inbox", Some("from:alice is:unread"), 10, None)),
        ["t1"]
    );
    assert_eq!(
        ids(&list(&db, "all", Some("label:finance"), 10, None)),
        ["t3"]
    );
    assert_eq!(
        ids(&list(&db, "inbox", Some("in:sent lunch"), 10, None)),
        ["t4"]
    );
}

#[test]
fn optimistic_archive_survives_stale_server_upsert_until_settled() {
    let db = seed();
    let change = ThreadAction::Archive.local_change();
    db.write_blocking(|tx| {
        threads::apply_local_mutation(tx, "a", &["t1".into()], "m1", &change, None, 1_000)
    })
    .unwrap();
    assert_eq!(ids(&list(&db, "inbox", None, 10, None)), ["t3", "t2"]);

    // A sync that raced the remote modify still says INBOX.
    let (t, m) = thread(
        "a",
        "t1",
        100,
        &["INBOX", "UNREAD"],
        "Quarterly report",
        "numbers attached",
    );
    db.write_blocking(|tx| threads::upsert_thread(tx, &t, &m, 1_100))
        .unwrap();
    assert_eq!(ids(&list(&db, "inbox", None, 10, None)), ["t3", "t2"]);

    // Long after settling, server truth wins again.
    db.write_blocking(|tx| threads::settle_mutation(tx, "a", "m1", 1_200))
        .unwrap();
    db.write_blocking(|tx| {
        threads::upsert_thread(tx, &t, &m, 1_200 + threads::SETTLED_MUTATION_GRACE_MS + 1)
    })
    .unwrap();
    assert_eq!(ids(&list(&db, "inbox", None, 10, None)), ["t3", "t2", "t1"]);
}

#[test]
fn mark_read_updates_thread_and_messages() {
    let db = seed();
    let change = ThreadAction::MarkRead.local_change();
    db.write_blocking(|tx| {
        threads::apply_local_mutation(tx, "a", &["t1".into()], "m2", &change, None, 1_000)
    })
    .unwrap();
    let detail = db
        .read_blocking(|c| threads::get_thread(c, "a", "t1"))
        .unwrap()
        .unwrap();
    assert!(!detail.thread.unread);
    assert!(detail.messages.iter().all(|m| !m.unread));
}

#[test]
fn labels_merge_by_name_and_delete_cleans_up() {
    let db = seed();
    let mailboxes = db
        .read_blocking(|c| meta::list_mailboxes(c, &["a".into(), "b".into()]))
        .unwrap();
    let finance = mailboxes.iter().find(|m| m.id == "label:Finance").unwrap();
    assert_eq!(finance.label_refs.len(), 2);
    assert_eq!(finance.total_count, 1);

    db.write_blocking(|tx| meta::delete_account(tx, "a"))
        .unwrap();
    assert_eq!(
        ids(&list(&db, "all", Some("invoice"), 10, None)),
        Vec::<&str>::new()
    );
    assert_eq!(ids(&list(&db, "inbox", None, 10, None)), ["t2"]);
}

#[test]
fn orphan_blobs_are_deleted_once_old() {
    use bolty_model::{Draft, DraftAttachment, DraftStatus};
    let db = seed();
    let attachment = |blob: &str| DraftAttachment {
        filename: "f".into(),
        mime_type: "text/plain".into(),
        size: 1,
        blob_id: Some(blob.into()),
        source: None,
    };
    let draft = Draft {
        id: "d".into(),
        account_id: "a".into(),
        thread_id: None,
        to: vec![],
        cc: vec![],
        bcc: vec![],
        subject: String::new(),
        body_html: String::new(),
        body_text: String::new(),
        quoted_html: None,
        quoted_text: None,
        in_reply_to: None,
        references: None,
        attachments: vec![attachment("kept")],
        status: DraftStatus::Local,
        last_error: None,
        scheduled_at: None,
        remind_at: None,
        gmail: None,
        created_at: 0,
        updated_at: 0,
    };
    db.write_blocking(|tx| {
        meta::put_blob(tx, "kept", b"1", 0)?;
        meta::put_blob(tx, "orphan", b"2", 0)?;
        meta::put_blob(tx, "fresh", b"3", 50)?;
        meta::save_draft(tx, &draft)?;
        meta::delete_orphan_blobs(tx, 10)
    })
    .unwrap();
    let present = |id: &str| {
        db.read_blocking(|c| meta::get_blob(c, id))
            .unwrap()
            .is_some()
    };
    assert!(present("kept"));
    assert!(!present("orphan"));
    assert!(present("fresh"));
}

#[test]
fn snippets_save_update_delete() {
    let db = seed();
    let snippet = |id: &str, name: &str| bolty_model::Snippet {
        id: id.into(),
        account_id: "a".into(),
        name: name.into(),
        body: "Hi {first_name}".into(),
        created_at: 1,
        updated_at: 1,
    };
    db.write_blocking(|tx| {
        meta::save_snippet(tx, &snippet("s1", "Thanks"))?;
        meta::save_snippet(tx, &snippet("s2", "Ack"))?;
        meta::save_snippet(tx, &snippet("s1", "Thank you"))
    })
    .unwrap();
    let names = |db: &Db| {
        db.read_blocking(|c| meta::list_snippets(c, &["a".into()]))
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&db), ["Ack", "Thank you"]);
    db.write_blocking(|tx| meta::delete_snippet(tx, "s2"))
        .unwrap();
    assert_eq!(names(&db), ["Thank you"]);
}

#[test]
fn mutation_does_not_touch_messages_that_arrived_after_it() {
    let db = seed();
    let change = ThreadAction::MarkRead.local_change();
    db.write_blocking(|tx| {
        threads::apply_local_mutation(tx, "a", &["t1".into()], "m3", &change, None, 1_000)
    })
    .unwrap();

    let (_, mut messages) = thread(
        "a",
        "t1",
        100,
        &["INBOX", "UNREAD"],
        "Quarterly report",
        "numbers attached",
    );
    let mut reply = messages[0].clone();
    reply.id = "t1-reply".into();
    reply.received_at = 2_000;
    messages.push(reply);
    let summary = bolty_model::gmail::summarize_thread("a", "t1", &messages, 0);
    db.write_blocking(|tx| threads::upsert_thread(tx, &summary, &messages, 2_100))
        .unwrap();

    let detail = db
        .read_blocking(|c| threads::get_thread(c, "a", "t1"))
        .unwrap()
        .unwrap();
    assert!(
        detail.thread.unread,
        "the reply is newer than the mark-read"
    );
    assert_eq!(
        detail.messages.iter().map(|m| m.unread).collect::<Vec<_>>(),
        [false, true]
    );
}

#[test]
fn replacing_labels_keeps_counts_and_drops_removed_labels() {
    let db = seed();
    let label = |id: &str| Label {
        id: id.into(),
        account_id: "a".into(),
        name: id.into(),
        system: true,
        color: None,
    };
    db.write_blocking(|tx| {
        meta::replace_labels(tx, "a", &[label("INBOX"), label("SENT")])?;
        meta::set_label_counts(
            tx,
            "a",
            &[meta::LabelCounts {
                label_id: "INBOX".into(),
                unread: 4,
                total: 9,
            }],
        )?;
        meta::replace_labels(tx, "a", &[label("INBOX")])
    })
    .unwrap();
    let mailboxes = db
        .read_blocking(|c| meta::list_mailboxes(c, &["a".into()]))
        .unwrap();
    let inbox = mailboxes.iter().find(|m| m.id == "inbox").unwrap();
    assert_eq!((inbox.unread_count, inbox.total_count), (4, 9));
    let labels = db.read_blocking(|c| meta::list_labels(c, "a")).unwrap();
    assert_eq!(
        labels.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
        ["INBOX"]
    );
}

#[test]
fn deleting_an_account_clears_its_kv_and_draft_blobs() {
    use bolty_model::{Draft, DraftAttachment, DraftStatus};
    let db = seed();
    let draft = Draft {
        id: "d".into(),
        account_id: "a".into(),
        thread_id: None,
        to: vec![],
        cc: vec![],
        bcc: vec![],
        subject: String::new(),
        body_html: String::new(),
        body_text: String::new(),
        quoted_html: None,
        quoted_text: None,
        in_reply_to: None,
        references: None,
        attachments: vec![DraftAttachment {
            filename: "f".into(),
            mime_type: "text/plain".into(),
            size: 1,
            blob_id: Some("mine".into()),
            source: None,
        }],
        status: DraftStatus::Local,
        last_error: None,
        scheduled_at: None,
        remind_at: None,
        gmail: None,
        created_at: 0,
        updated_at: 0,
    };
    db.write_blocking(|tx| {
        meta::put_blob(tx, "mine", b"1", 0)?;
        meta::put_blob(tx, "other", b"2", 0)?;
        meta::save_draft(tx, &draft)?;
        meta::kv_set(tx, &meta::metadata_key("a"), &1_i64)?;
        meta::delete_account(tx, "a")
    })
    .unwrap();
    assert!(
        db.read_blocking(|c| meta::kv_get::<i64>(c, &meta::metadata_key("a")))
            .unwrap()
            .is_none()
    );
    assert!(
        db.read_blocking(|c| meta::get_blob(c, "mine"))
            .unwrap()
            .is_none()
    );
    assert!(
        db.read_blocking(|c| meta::get_blob(c, "other"))
            .unwrap()
            .is_some()
    );
}

#[test]
fn claiming_a_draft_for_send_fails_after_undo() {
    use bolty_model::{Draft, DraftStatus};
    let db = seed();
    let draft = |status: DraftStatus| Draft {
        id: "d".into(),
        account_id: "a".into(),
        thread_id: None,
        to: vec!["x@y.com".into()],
        cc: vec![],
        bcc: vec![],
        subject: String::new(),
        body_html: String::new(),
        body_text: String::new(),
        quoted_html: None,
        quoted_text: None,
        in_reply_to: None,
        references: None,
        attachments: vec![],
        status,
        last_error: None,
        scheduled_at: Some(0),
        remind_at: None,
        gmail: None,
        created_at: 0,
        updated_at: 0,
    };
    db.write_blocking(|tx| meta::save_draft(tx, &draft(DraftStatus::Local)))
        .unwrap();
    assert!(
        db.write_blocking(|tx| meta::claim_draft_for_send(tx, "d"))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        db.read_blocking(|c| meta::get_draft(c, "d"))
            .unwrap()
            .unwrap()
            .status,
        DraftStatus::Local
    );

    db.write_blocking(|tx| meta::save_draft(tx, &draft(DraftStatus::Scheduled)))
        .unwrap();
    let claimed = db
        .write_blocking(|tx| meta::claim_draft_for_send(tx, "d"))
        .unwrap()
        .unwrap();
    assert_eq!(claimed.status, DraftStatus::Sending);
    assert!(
        db.write_blocking(|tx| meta::claim_draft_for_send(tx, "d"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn search_contacts_matches_name_or_address_prefixes() {
    let db = seed();
    let find = |q: &str| {
        db.read_blocking({
            let q = q.to_string();
            move |c| threads::search_contacts(c, &q, 5, 1_000)
        })
        .unwrap()
        .into_iter()
        .map(|c| (c.name, c.email))
        .collect::<Vec<_>>()
    };
    let alice = vec![("Alice Smith".to_string(), "alice@example.com".to_string())];
    assert_eq!(find("smi"), alice);
    assert_eq!(find("ALI"), alice);
    assert!(find("").is_empty());
    assert!(find("example").is_empty());
    assert!(find("%").is_empty());
}

#[test]
fn search_contacts_ranks_people_you_wrote_to_first() {
    let db = seed();
    // Two messages to Alicia outweigh Alice's five to us.
    db.write_blocking(|tx| {
        for id in ["t9", "t10"] {
            let (t, mut m) = thread("a", id, 900, &["SENT"], "Hi", "hello");
            m[0].from = "Me <a@x.com>".into();
            m[0].to = vec!["Alicia Keys <alicia@other.com>".into()];
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    let found = db
        .read_blocking(|c| threads::search_contacts(c, "ali", 5, 1_000))
        .unwrap()
        .into_iter()
        .map(|c| c.email)
        .collect::<Vec<_>>();
    assert_eq!(found, ["alicia@other.com", "alice@example.com"]);
}

#[test]
fn search_contacts_skips_automated_senders() {
    let db = seed();
    db.write_blocking(|tx| {
        for (id, from) in [
            ("t11", "Alice Bank <notify@bank.com>"),
            ("t12", "Alice <no-reply@shop.com>"),
            (
                "t13",
                "1axcrb Alice <bounce+alice=gmail.com@mail.example.com>",
            ),
        ] {
            let (t, mut m) = thread("a", id, 950, &["INBOX"], "Ping", "x");
            m[0].from = from.into();
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    let found = db
        .read_blocking(|c| threads::search_contacts(c, "ali", 5, 1_000))
        .unwrap()
        .into_iter()
        .map(|c| c.email)
        .collect::<Vec<_>>();
    assert_eq!(found, ["alice@example.com"]);
}

const DAY: i64 = 86_400_000;

/// Writes one message per (id, at, labels, from, to) and returns what `query` finds at `now`.
fn contacts_after(mail: &[(&str, i64, &[&str], &str, &str)], query: &str, now: i64) -> Vec<String> {
    let db = seed();
    let mail: Vec<_> = mail
        .iter()
        .map(|&(id, at, labels, from, to)| {
            let labels: Vec<String> = labels.iter().map(|l| l.to_string()).collect();
            (id.to_string(), at, labels, from.to_string(), to.to_string())
        })
        .collect();
    db.write_blocking(move |tx| {
        for (id, at, labels, from, to) in &mail {
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let (t, mut m) = thread("a", id, *at, &labels, "Hi", "hello");
            m[0].from = from.clone();
            m[0].to = vec![to.clone()];
            threads::upsert_thread(tx, &t, &m, *at)?;
        }
        Ok(())
    })
    .unwrap();
    let query = query.to_string();
    db.read_blocking(move |c| threads::search_contacts(c, &query, 5, now))
        .unwrap()
        .into_iter()
        .map(|c| c.email)
        .collect()
}

#[test]
fn search_contacts_ranks_who_you_write_to_lately_first() {
    let me = "Me <a@x.com>";
    let found = contacts_after(
        &[
            ("t30", 0, &["SENT"], me, "Bram Old <bram@old.com>"),
            ("t31", DAY, &["SENT"], me, "Bram Old <bram@old.com>"),
            ("t32", 2 * DAY, &["SENT"], me, "Bram Old <bram@old.com>"),
            ("t33", 199 * DAY, &["SENT"], me, "Bria New <bria@new.com>"),
        ],
        "br",
        200 * DAY,
    );
    assert_eq!(found, ["bria@new.com", "bram@old.com"]);
}

#[test]
fn search_contacts_ranks_people_above_newsletters() {
    let promo = &["INBOX", "CATEGORY_PROMOTIONS"][..];
    let found = contacts_after(
        &[
            (
                "t40",
                10 * DAY,
                promo,
                "Cleo News <cleo@news.com>",
                "a@x.com",
            ),
            (
                "t41",
                11 * DAY,
                promo,
                "Cleo News <cleo@news.com>",
                "a@x.com",
            ),
            (
                "t42",
                DAY,
                &["INBOX"],
                "Clara Person <clara@p.com>",
                "a@x.com",
            ),
        ],
        "cl",
        12 * DAY,
    );
    assert_eq!(found, ["clara@p.com", "cleo@news.com"]);
}

#[test]
fn search_contacts_offers_the_users_other_addresses() {
    let found = contacts_after(
        &[("t50", DAY, &["SENT"], "Me <a@x.com>", "B <b@x.com>")],
        "b@",
        2 * DAY,
    );
    assert_eq!(found, ["b@x.com"]);
}

#[test]
fn search_contacts_names_people_as_they_name_themselves() {
    let db = seed();
    db.write_blocking(|tx| {
        for (id, from, to) in [
            ("t60", "Me <a@x.com>", "dana@d.com"),
            ("t61", "Me <a@x.com>", "Dee <dana@d.com>"),
            ("t62", "Dana Diaz <dana@d.com>", "a@x.com"),
            ("t63", "Me <a@x.com>", "b@x.com"),
        ] {
            let (t, mut m) = thread("a", id, 500, &["INBOX"], "Hi", "x");
            m[0].from = from.into();
            m[0].to = vec![to.into()];
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    let names = |q: &'static str| {
        db.read_blocking(move |c| threads::search_contacts(c, q, 5, 1_000))
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names("dana"), ["Dana Diaz"]);
    // Their own account's name, not one made up from "b@x.com".
    assert_eq!(names("b@"), ["b"]);
}

#[test]
fn sent_mail_is_only_what_the_user_sent_newest_first() {
    let db = seed();
    db.write_blocking(|tx| {
        for (id, at, label, body) in [
            ("t20", 900, "SENT", "older"),
            ("t21", 950, "SENT", "newer"),
            ("t22", 990, "DRAFT", "unsent"),
        ] {
            let (t, mut m) = thread("a", id, at, &[label], "Hi", body);
            m[0].from = "Me <a@x.com>".into();
            m[0].to = vec!["Alicia Keys <alicia@other.com>".into()];
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    let sent = db.read_blocking(|c| threads::sent_mail(c, 10)).unwrap();
    let bodies: Vec<_> = sent.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["newer", "older"]);
    assert_eq!(sent[0].to, ["Alicia Keys <alicia@other.com>"]);
}

#[test]
fn recent_searches_dedupe_and_cap() {
    let db = Db::open_in_memory().unwrap();
    db.write_blocking(|tx| {
        for q in ["one", "two", "One", "  ", "3", "4", "5", "6", "7", "8", "9"] {
            meta::remember_search(tx, q)?;
        }
        Ok(())
    })
    .unwrap();
    let list = db.read_blocking(meta::recent_searches).unwrap();
    assert_eq!(list, ["9", "8", "7", "6", "5", "4", "3", "One"]);
}

fn found(db: &Db, query: &str) -> threads::Found {
    db.read_blocking(|c| {
        threads::find_threads(
            c,
            &threads::ListQuery {
                mailbox: "all".into(),
                search: Some(SearchQuery::parse(query)),
                limit: 20,
                now: 1_000,
                ..Default::default()
            },
            Some(0),
        )
    })
    .unwrap()
}

fn found_ids(db: &Db, query: &str) -> Vec<String> {
    found(db, query).threads.into_iter().map(|t| t.id).collect()
}

#[test]
fn finds_phrases_and_alternatives() {
    let db = seed();
    for (query, want) in [
        ("\"pizza or sushi\"", vec!["t2"]),
        ("\"sushi pizza\"", vec![]),
        ("sushi pizza", vec!["t2"]),
        ("\"sush\"", vec![]),
        ("subject:\"invoice 42\"", vec!["t3"]),
        ("subject:\"please pay\"", vec![]),
        ("pizza OR invoice", vec!["t3", "t2"]),
        ("lunch (pizza OR invoice)", vec!["t2"]),
        ("(lunch pizza) OR (invoice pay)", vec!["t3", "t2"]),
        ("label:finance OR pizza", vec!["t3", "t2"]),
        ("label:finance OR is:unread", vec!["t3", "t1"]),
        ("(label:finance OR is:unread) pay", vec!["t3"]),
        ("subject:(quarterly OR lunch) in:inbox", vec!["t2", "t1"]),
        ("lunch & pizza", vec!["t2"]),
        ("& pizza lunch", vec!["t2"]),
        ("&", vec![]),
        ("in:inbox OR", vec!["t3", "t2", "t1"]),
    ] {
        let mut got = found_ids(&db, query);
        got.sort_by(|a, b| b.cmp(a));
        assert_eq!(got, want, "{query}");
        let page = list(&db, "all", Some(query), 10, None);
        assert_eq!(ids(&page), want, "newest first: {query}");
    }
}

#[test]
fn a_letter_wrong_still_finds_it() {
    let db = seed();
    for (query, want) in [
        ("quartrely", "t1"),
        ("quaterly report", "t1"),
        ("quarterrly report", "t1"),
        ("Quarterky reqort", "t1"),
        ("inv0ice", "t3"),
        ("subject:invoixe pay", "t3"),
        // Every word is in some mail, but only one of them in this one.
        ("lunch pazza", "t2"),
        ("quarterly invoce OR reprt", "t1"),
    ] {
        let page = found(&db, query);
        assert!(page.respelled, "{query}");
        assert_eq!(page.threads[0].id, want, "{query}");
    }
    for query in ["\"quartrely\"", "invoice 43", "quxxterly", "piz label:nope"] {
        let page = found(&db, query);
        assert!(page.threads.is_empty() && !page.respelled, "{query}");
    }
    assert!(!found(&db, "quarterly").respelled);
}

#[test]
fn a_word_found_elsewhere_can_be_the_wrong_one() {
    let db = seed();
    db.write_blocking(|tx| {
        for (id, subject) in [("w1", "Form for the trip"), ("w2", "Letter from the bank")] {
            let (t, m) = thread("a", id, 600, &["INBOX"], subject, "x");
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    let page = found(&db, "letter form bank");
    assert_eq!((page.threads[0].id.as_str(), page.respelled), ("w2", true));
}

#[test]
fn searches_all_of_a_long_mail() {
    let db = seed();
    let filler = "lorem ipsum dolor sit amet ".repeat(8_000);
    let body = format!("{filler}\nzanzibar\n{filler}");
    let (t, m) = thread("a", "long", 600, &["INBOX"], "Long", &body);
    db.write_blocking(|tx| threads::upsert_thread(tx, &t, &m, 1_000))
        .unwrap();
    assert_eq!(found_ids(&db, "zanzibar"), ["long"]);
}

#[test]
fn an_older_index_is_completed_in_the_background() {
    let db = seed();
    db.write_blocking(|tx| {
        let (t, m) = thread("a", "long", 600, &["INBOX"], "Long", "zanzibar at the end");
        threads::upsert_thread(tx, &t, &m, 1_000)?;
        tx.execute_batch(
            "DELETE FROM threads_fts WHERE rowid = (SELECT rowid FROM threads WHERE id = 'long');
             INSERT INTO search_backlog SELECT rowid FROM threads WHERE id = 'long';
             INSERT INTO search_backlog VALUES (999);",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(found_ids(&db, "zanzibar").is_empty());
    let index = || {
        db.write_blocking(|tx| threads::index_backlog(tx, 1))
            .unwrap()
    };
    assert_eq!([index(), index(), index()], [true, true, false]);
    assert_eq!(found_ids(&db, "zanzibar"), ["long"]);
    assert_eq!(found_ids(&db, "long"), ["long"]);
}

#[test]
fn ranks_the_mail_about_it_first() {
    let db = Db::open_in_memory().unwrap();
    db.write_blocking(|tx| {
        meta::upsert_account(tx, &account("a"))?;
        let add = |id: &str, at, subject: &str, body: &str| {
            let (t, m) = thread("a", id, at, &["INBOX"], subject, body);
            threads::upsert_thread(tx, &t, &m, 1_000)
        };
        add("about", 100, "Passport renewal", "Bring the passport.")?;
        add("body", 101, "Trip", "Do not forget your passport.")?;
        add("prefix", 102, "Trip", "Do not forget your passports.")?;
        for i in 0..40 {
            let body = format!("{} passport", "many other words about nothing ".repeat(20));
            add(&format!("m{i}"), 200 + i, "Newsletter", &body)?;
            add(&format!("n{i}"), 300 + i, "Other", "nothing here")?;
        }
        Ok(())
    })
    .unwrap();
    let got = found_ids(&db, "passport");
    assert_eq!(got[..4], ["about", "body", "prefix", "m39"], "{got:?}");
}

#[test]
fn ranked_pages_hold_each_thread_once() {
    let db = Db::open_in_memory().unwrap();
    db.write_blocking(|tx| {
        meta::upsert_account(tx, &account("a"))?;
        meta::upsert_account(tx, &account("b"))?;
        for i in 0..23 {
            let acct = if i % 2 == 0 { "a" } else { "b" };
            let (t, m) = thread(acct, &format!("p{i}"), i / 4, &["INBOX"], "Report", "same");
            threads::upsert_thread(tx, &t, &m, 1_000)?;
        }
        Ok(())
    })
    .unwrap();
    for (query, respelled) in [("report", false), ("repotr", true)] {
        let (mut from, mut seen) = (Some(0), Vec::new());
        while let Some(offset) = from {
            let page = db
                .read_blocking(|c| {
                    threads::find_threads(
                        c,
                        &threads::ListQuery {
                            mailbox: "inbox".into(),
                            search: Some(SearchQuery::parse(query)),
                            limit: 5,
                            now: 1_000,
                            ..Default::default()
                        },
                        Some(offset),
                    )
                })
                .unwrap();
            assert_eq!(page.respelled, respelled);
            seen.extend(page.threads.into_iter().map(|t| t.id));
            from = match page.next {
                Some(threads::NextPage::Offset(from)) => Some(from),
                None => None,
                other => panic!("{other:?}"),
            };
        }
        assert_eq!(seen.len(), 23);
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 23);
    }
    let first = list(&db, "all", Some("repotr"), 20, None);
    let second = list(&db, "all", Some("repotr"), 20, first.next_cursor.clone());
    assert_eq!((first.threads.len(), second.threads.len()), (20, 3));
    let past = list(&db, "all", Some("report"), 23, None);
    assert!(past.next_cursor.is_none());
}
