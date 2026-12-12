use super::*;

#[tokio::test]
async fn export_page_preserves_owner_and_job_run_admission() {
    let dir = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = owner(&db).await;
    let other = firemage_queries::add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let runtime = runtime(dir.path(), db, 10);
    let job = runtime.host.define(&owner, spec("job")).await.unwrap();
    let filter = NetworkEventFilter::default();
    let orphan = firemage_queries::event_row(&owner, &job.id, None, &flow(1)).unwrap();
    firemage_queries::insert_events(&runtime.host.db, vec![orphan])
        .await
        .unwrap();
    assert!(
        runtime
            .netmon()
            .network_event_page(&owner, &job.id, &filter)
            .await
            .unwrap()
            .events
            .is_empty()
    );
    assert!(
        runtime
            .netmon()
            .network_event_page(&other, &job.id, &filter)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );

    let first = firemage_queries::insert_run(&runtime.host.db, &owner, &job.id, None)
        .await
        .unwrap();
    let latest = firemage_queries::insert_run(&runtime.host.db, &owner, &job.id, None)
        .await
        .unwrap();
    let rows = [(&first.id, 1000), (&latest.id, 2000)]
        .into_iter()
        .map(|(run, at)| {
            firemage_queries::event_row(&owner, &job.id, Some(run), &flow(at)).unwrap()
        })
        .collect();
    firemage_queries::insert_events(&runtime.host.db, rows)
        .await
        .unwrap();
    let page = runtime
        .netmon()
        .network_event_page(&owner, &job.id, &filter)
        .await
        .unwrap();
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].at, 2000);
    assert_eq!(page.events[0].run.as_deref(), Some(latest.id.as_str()));
    let selected = NetworkEventFilter {
        run: Some(first.id.clone()),
        ..Default::default()
    };
    let page = runtime
        .netmon()
        .network_event_page(&owner, &job.id, &selected)
        .await
        .unwrap();
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].at, 1000);

    let mut other_spec = spec("job");
    other_spec.name = "other-job".into();
    other_spec.network = None;
    other_spec.monitoring = Default::default();
    let other_job = runtime.host.define(&owner, other_spec).await.unwrap();
    assert!(
        runtime
            .netmon()
            .network_event_page(&owner, &other_job.id, &selected)
            .await
            .unwrap_err()
            .is::<firemage_queries::NotFound>()
    );
    let mut persistent_spec = spec("persistent");
    persistent_spec.name = "persistent".into();
    persistent_spec.network = None;
    persistent_spec.monitoring = Default::default();
    let persistent = runtime.host.define(&owner, persistent_spec).await.unwrap();
    assert!(
        runtime
            .netmon()
            .network_event_page(&owner, &persistent.id, &selected)
            .await
            .is_err()
    );
}
