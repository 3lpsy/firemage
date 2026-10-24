use super::*;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn export_pages_match_lists_without_issuing_counts() {
    let mut db = db().await;
    seed(&db).await;
    let statements = Arc::new(Mutex::new(Vec::new()));
    let recorded = statements.clone();
    db.set_metric_callback(move |info| recorded.lock().unwrap().push(info.statement.sql.clone()));

    for mut filter in [
        NetworkEventFilter::default(),
        NetworkEventFilter {
            run: Some(RUN.into()),
            kind: Some("http,drop".into()),
            protocol: Some(firemage_wire::NetworkProtocol::Http),
            verdict: Some(Verdict::Allowed),
            q: Some("api.example".into()),
            port: Some(443),
            since: Some(1001),
            until: Some(1004),
            ..Default::default()
        },
        NetworkEventFilter {
            q: Some("cdn_example".into()),
            ..Default::default()
        },
        NetworkEventFilter {
            q: Some("cdn%example".into()),
            ..Default::default()
        },
        NetworkEventFilter {
            protocol: Some(firemage_wire::NetworkProtocol::WebSocket),
            ..Default::default()
        },
    ] {
        filter.limit = Some(2);
        let mut ids = Vec::new();
        loop {
            statements.lock().unwrap().clear();
            let list = network_events(&db, OWNER, VM, &filter).await.unwrap();
            assert_eq!(
                statements
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|sql| sql.to_ascii_uppercase().contains("COUNT("))
                    .count(),
                2,
                "the ordinary list still supplies its totals"
            );
            statements.lock().unwrap().clear();
            let page = network_event_page(&db, OWNER, VM, &filter).await.unwrap();
            let issued = std::mem::take(&mut *statements.lock().unwrap());
            assert_eq!(issued.len(), 1, "{issued:?}");
            assert!(
                !issued[0].to_ascii_uppercase().contains("COUNT("),
                "{issued:?}"
            );
            assert_eq!(
                serde_json::to_value(&page.events).unwrap(),
                serde_json::to_value(&list.events).unwrap()
            );
            assert_eq!(page.next_before, list.next_before);
            ids.extend(page.events.iter().map(|row| row.id));
            let Some(before) = page.next_before else {
                break;
            };
            filter.before = Some(before);
        }
        assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
    }

    let empty = network_event_page(&db, OTHER, VM, &NetworkEventFilter::default())
        .await
        .unwrap();
    assert!(empty.events.is_empty());
    assert!(empty.next_before.is_none());
    statements.lock().unwrap().clear();
    for filter in [
        NetworkEventFilter {
            run: Some("invalid".into()),
            ..Default::default()
        },
        NetworkEventFilter {
            limit: Some(1001),
            ..Default::default()
        },
        NetworkEventFilter {
            kind: Some("invalid".into()),
            ..Default::default()
        },
    ] {
        assert!(network_event_page(&db, OWNER, VM, &filter).await.is_err());
    }
    assert!(
        network_event_page(&db, "invalid", VM, &NetworkEventFilter::default())
            .await
            .is_err()
    );
    assert!(
        statements.lock().unwrap().is_empty(),
        "invalid input must not query storage"
    );
}
