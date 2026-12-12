use std::{future::Future, task::Poll, time::Duration};

#[tokio::test]
async fn cancelled_queries_keep_the_in_memory_database() {
    let db = super::connect("sqlite::memory:").await.unwrap();
    let pool = db.get_sqlite_connection_pool();
    for _ in 0..20 {
        // Drop each query after one poll, while it acquires the pool's idle connection.
        while pool.num_idle() == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let mut query = Box::pin(super::users(&db));
        std::future::poll_fn(|context| {
            let _ = query.as_mut().poll(context);
            Poll::Ready(())
        })
        .await;
        drop(query);
        super::users(&db).await.unwrap();
    }
}
