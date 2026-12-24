//! `upgrade/0.0.3.sql` = dump of database of oldest release that can be upgraded.
#![cfg(feature = "integration")]

use serval::db::{self, Repository, RouteFilter, models::RouteId};
use sqlx::PgPool;
use testcontainers::ImageExt;
use testcontainers::runners::AsyncRunner;
use testcontainers_modules::postgres::Postgres;

const POSTGRES_TAG: &str = "16-alpine";
const SNIPPET: &str = "T6U-cHwE6cpUBNAKs95CoxWxn2tYmxOWScwgm12EuqjDrtsNLvymIV9WkHeaYtdP";

/// Dropped columns too.
async fn schema(db: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "WITH tables AS (
             SELECT oid, relname FROM pg_class
             WHERE relnamespace = 'public'::regnamespace AND relkind = 'r'
         )
         SELECT format('%s %s %s: %s %s %s', relname, attnum, attname,
                       format_type(atttypid, atttypmod), attnotnull, pg_get_expr(adbin, adrelid))
         FROM tables JOIN pg_attribute ON attrelid = oid AND attnum > 0
         LEFT JOIN pg_attrdef ON adrelid = attrelid AND adnum = attnum
         UNION ALL
         SELECT pg_get_indexdef(indexrelid) FROM tables JOIN pg_index ON indrelid = oid
         UNION ALL
         SELECT format('%s %s: %s', relname, conname, pg_get_constraintdef(pg_constraint.oid))
         FROM tables JOIN pg_constraint ON conrelid = tables.oid
         UNION ALL
         SELECT format('%s: %s', sequencename, max_value) FROM pg_sequences
         ORDER BY 1",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn an_older_database_becomes_like_a_new_one_and_keeps_its_snippets() {
    let postgres = Postgres::default()
        .with_tag(POSTGRES_TAG)
        .start()
        .await
        .expect("failed to start postgres container");
    let host = postgres.get_host().await.unwrap();
    let port = postgres.get_host_port_ipv4(5432).await.unwrap();
    let server = format!("postgres://postgres:postgres@{host}:{port}");

    let older = PgPool::connect(&format!("{server}/postgres"))
        .await
        .unwrap();
    sqlx::raw_sql("CREATE DATABASE new")
        .execute(&older)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!("upgrade/0.0.3.sql"))
        .execute(&older)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO users VALUES ('ann', true)")
        .execute(&older)
        .await
        .unwrap();

    let older = db::connect(&format!("{server}/postgres"), 2).await.unwrap();
    let new = db::connect(&format!("{server}/new"), 2).await.unwrap();
    let expected = schema(&new).await;
    assert!(expected.len() > 20);
    assert_eq!(schema(&older).await, expected);

    let id = RouteId::from_signed(SNIPPET.to_owned());
    let repository = Repository::new(older.clone());
    assert_eq!(repository.history_count(&id).await.unwrap(), 2);
    let snippet = repository.fetch_route_meta(&id).await.unwrap().unwrap();
    assert_eq!(snippet.annotations.title.as_deref(), Some("Greeting"));

    let listed = repository.list_routes(&RouteFilter::default(), 9).await;
    let times: Vec<_> = listed.unwrap().iter().map(|r| r.updated_at).collect();
    let newest = &repository.list_history_page(&id, None, 1).await.unwrap()[0];
    assert_eq!(times, [newest.changed_at]);

    assert_eq!(repository.admins().await.unwrap(), ["ann"]);

    // Second start finds nothing to do.
    db::connect(&format!("{server}/postgres"), 2).await.unwrap();
}
