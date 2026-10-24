use crate::*;
use firemage_wire::PageQuery;
use serde_json::json;

async fn owners() -> (DatabaseConnection, String, String) {
    let db = connect("sqlite::memory:").await.unwrap();
    let owner = add_user(&db, "owner".into(), None, false, None)
        .await
        .unwrap()
        .id;
    let other = add_user(&db, "other".into(), None, false, None)
        .await
        .unwrap()
        .id;
    (db, owner, other)
}
#[tokio::test]
async fn vm_pages_keep_filters_totals_and_owner_scope() {
    let (db, owner, other) = owners().await;
    for n in 0..23 {
        let name = format!("vm-{n:02}");
        let spec = json!({"name":name,"vcpus":2,"memory_mib":512,"kind":if n==0 {"job"} else {"persistent"}, "kernel":{"kind":"kernel","name":"vmlinux"}});
        insert_vm(
            &db,
            &owner,
            &name,
            spec.to_string(),
            format!("/tmp/{name}.sock"),
        )
        .await
        .unwrap();
    }
    insert_vm(
        &db,
        &other,
        "private",
        json!({"name":"private","vcpus":64,"memory_mib":4096}).to_string(),
        "/tmp/private.sock".into(),
    )
    .await
    .unwrap();
    let query = PageQuery {
        page: 2,
        ..Default::default()
    };
    let (page, summary) = vm_page(&db, Some(&owner), &query, "", "").await.unwrap();
    assert_eq!(
        (
            page.items.len(),
            page.total,
            page.resource_total,
            page.items[0].name.as_str()
        ),
        (10, 23, 23, "vm-10")
    );
    assert_eq!((summary.vcpus, summary.memory_mib), (46, 11776));
    let (page, _) = vm_page(
        &db,
        Some(&owner),
        &PageQuery {
            search: "vm-00".into(),
            ..query.clone()
        },
        "",
        "job",
    )
    .await
    .unwrap();
    assert_eq!(
        (page.items.len(), page.total, page.resource_total, page.page),
        (1, 1, 23, 1)
    );
    let (page, _) = vm_page(
        &db,
        Some(&owner),
        &PageQuery {
            search: "%".into(),
            ..query
        },
        "",
        "",
    )
    .await
    .unwrap();
    assert!(page.items.is_empty());
    assert!(
        vm_page(&db, Some(&owner), &PageQuery::default(), "nonsense", "")
            .await
            .is_err()
    );
    assert_eq!(kernel_usage_counts(&db).await.unwrap()["vmlinux"], 23);
}

#[tokio::test]
async fn asset_pages_support_unicode_and_count_each_vm_once() {
    let (db, owner, other) = owners().await;
    let mut ids = Vec::new();
    for n in 0..26 {
        let id = uuid::Uuid::new_v4().to_string();
        insert_file_asset(
            &db,
            firemage_orm::file_assets::Model {
                id: id.clone(),
                owner_id: if n == 25 {
                    other.clone()
                } else {
                    owner.clone()
                },
                alias: format!("asset-{n:02}"),
                filename: format!("ÉTÉ-{n:02}.txt"),
                storage_name: None,
                size_bytes: 0,
                sha256: "0".repeat(64),
                created_at: 1,
                updated_at: 1,
            },
        )
        .await
        .unwrap();
        ids.push(id);
    }
    let query = PageQuery {
        page: 99,
        search: "été".into(),
        ..Default::default()
    };
    let page = file_asset_page(&db, &owner, &query).await.unwrap();
    assert_eq!(
        (page.items.len(), page.page, page.total, page.resource_total),
        (5, 3, 25, 25)
    );
    assert_eq!(page.items[0].alias, "asset-20");
    let spec = json!({"name":"vm","userdata_asset":ids[0],"attachments":[{"asset_id":ids[0],"destination":"/a"},{"asset_id":ids[0],"destination":"/b"}]});
    insert_vm(&db, &owner, "vm", spec.to_string(), "/tmp/vm.sock".into())
        .await
        .unwrap();
    let counts = file_asset_usage_counts(&db, &owner, &ids).await.unwrap();
    assert_eq!(counts[&ids[0]], 1);
    assert!(!counts.contains_key(&ids[25]));
    assert_eq!(counts[&ids[1]], 0);
}

#[tokio::test]
async fn activity_pages_reach_entries_beyond_old_limit_without_other_owners() {
    let (db, owner, other) = owners().await;
    for _ in 0..211 {
        record_activity(&db, &owner, "owner", "test", "vm")
            .await
            .unwrap();
    }
    record_activity(&db, &other, "other", "private", "vm")
        .await
        .unwrap();
    let query = PageQuery {
        page: 22,
        ..Default::default()
    };
    let page = activity_page(&db, Some(&owner), &query).await.unwrap();
    assert_eq!((page.items.len(), page.total, page.page), (1, 211, 22));
    assert_eq!(page.items[0].actor, "owner");
    let page = activity_page(&db, None, &PageQuery::default())
        .await
        .unwrap();
    assert_eq!(page.total, 212);
}

#[tokio::test]
async fn queued_stops_override_filters_and_running_totals_with_owner_scope() {
    let (db, owner, other) = owners().await;
    let mut rows = Vec::new();
    for (name, actor, state) in [
        ("queued", owner.as_str(), "running"),
        ("running", owner.as_str(), "running"),
        ("persisted", owner.as_str(), "stopping"),
        ("private", other.as_str(), "running"),
    ] {
        let row = insert_vm(
            &db,
            actor,
            name,
            json!({"name":name,"vcpus":2,"memory_mib":512}).to_string(),
            format!("/tmp/{name}.sock"),
        )
        .await
        .unwrap();
        rows.push(set_vm_state(&db, row, state, None, None).await.unwrap());
    }
    let pending = vec![rows[0].id.clone(), rows[3].id.clone()];
    let (page, summary) = vm_page_with_stops(
        &db,
        Some(&owner),
        &PageQuery::default(),
        "stopping",
        "",
        &pending,
    )
    .await
    .unwrap();
    assert_eq!(
        (page.total, page.resource_total, summary.running),
        (2, 3, 1)
    );
    assert_eq!(
        page.items
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        ["persisted", "queued"]
    );
    let (page, summary) = vm_page_with_stops(
        &db,
        Some(&owner),
        &PageQuery::default(),
        "running",
        "",
        &pending,
    )
    .await
    .unwrap();
    assert_eq!((page.total, summary.running), (1, 1));
    assert_eq!(page.items[0].name, "running");
    let (page, summary) =
        vm_page_with_stops(&db, None, &PageQuery::default(), "stopping", "", &pending)
            .await
            .unwrap();
    assert_eq!(
        (page.total, page.resource_total, summary.running),
        (3, 4, 1)
    );
}
