//! Change to several tables = one statement or one transaction. Blocks are written once, ledger only grows.

use sqlx::{PgPool, QueryBuilder};

use super::models::{
    CacheMode, ContentHash, DeliveryRecord, HistoryEntry, RouteAnnotations, RouteDetailPage,
    RouteId, RouteMeta, RouteSummary,
};

pub struct CreateRoute<'a> {
    pub id: RouteId,
    pub hash: ContentHash,
    pub content: &'a str,
    pub content_type: &'a str,
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub owner_id: Option<&'a str>,
    pub editor_id: &'a str,
}

/// `None`: leave. `Some(None)`: clear.
pub struct RouteMetadataPatch<'a> {
    pub content_type: Option<&'a str>,
    pub title: Option<Option<&'a str>>,
    pub description: Option<Option<&'a str>>,
}

/// `None` narrows nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct RouteFilter<'a> {
    /// Who asks. `None`: admin.
    pub visible_to: Option<&'a str>,
    pub owner: Option<&'a str>,
    /// In title without case, in id with it.
    pub text: Option<&'a str>,
    /// Last row caller has.
    pub after: Option<(chrono::DateTime<chrono::Utc>, &'a str)>,
}

/// Binds as `$2` to `$7`. Flag beside each value tells "clear" from "leave".
macro_rules! set_metadata {
    () => {
        "content_type = CASE WHEN $2 THEN $3::text ELSE content_type END,
         title = CASE WHEN $4 THEN $5::text ELSE title END,
         description = CASE WHEN $6 THEN $7::text ELSE description END"
    };
}

/// Adds a version if text is another one. Lock comes first: second edit waits, then compares with first one's text and is
/// newer than it, whatever clock says. `now()` alone is when its transaction began.
macro_rules! next_version {
    ($hash:literal, $editor:literal $(, if $condition:literal)?) => {
        concat!(
            "before AS (
                SELECT id, target_hash AS hash, updated_at AS at FROM routes WHERE id = $1 ",
            $("AND ", $condition,)?
            " FOR NO KEY UPDATE
            ), next AS (
                INSERT INTO pointer_history (route_id, target_hash, editor_id, changed_at)
                SELECT id, ", $hash, ", ", $editor, ", greatest(now(), at + interval '1 microsecond')
                FROM before WHERE hash <> ", $hash, "
                RETURNING changed_at
            )"
        )
    };
}

#[derive(Clone)]
pub struct Repository {
    pool: PgPool,
}

const DEFAULT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

impl Repository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// False: id is taken, nothing was written.
    pub async fn create_route(&self, params: CreateRoute<'_>) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO content_blocks (hash_id, content) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(params.hash.as_str())
        .bind(params.content)
        .execute(&mut *tx)
        .await?;

        let history_id = sqlx::query_scalar::<_, i64>(
            r"
            WITH inserted_route AS (
                INSERT INTO routes (id, target_hash, content_type, title, description, owner_id)
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (id) DO NOTHING
                RETURNING id
            )
            INSERT INTO pointer_history (route_id, target_hash, editor_id)
            SELECT id, $2, $7
            FROM inserted_route
            RETURNING id
            ",
        )
        .bind(params.id.as_str())
        .bind(params.hash.as_str())
        .bind(params.content_type)
        .bind(params.title)
        .bind(params.description)
        .bind(params.owner_id)
        .bind(params.editor_id)
        .fetch_optional(&mut *tx)
        .await?;

        if history_id.is_none() {
            tx.rollback().await?;
            return Ok(false);
        }

        tx.commit().await?;
        Ok(true)
    }

    /// One statement: all is saved or nothing. Only other text adds a version: client may ask again when it heard no answer.
    pub async fn update_route(
        &self,
        id: &RouteId,
        content: Option<(&ContentHash, &str)>,
        patch: RouteMetadataPatch<'_>,
        editor_id: &str,
    ) -> Result<Option<RouteAnnotations>, sqlx::Error> {
        const METADATA: &str = concat!(
            "UPDATE routes SET ",
            set_metadata!(),
            " WHERE id = $1 RETURNING content_type, title, description"
        );
        const CONTENT: &str = concat!(
            "WITH ",
            next_version!("$8", "$10"),
            ", block AS (
                INSERT INTO content_blocks (hash_id, content)
                SELECT $8::text, $9::text FROM before
                ON CONFLICT DO NOTHING
            )
            UPDATE routes SET target_hash = $8, updated_at = coalesce((SELECT changed_at FROM next), updated_at), ",
            set_metadata!(),
            " FROM before WHERE routes.id = before.id
            RETURNING content_type, title, description"
        );

        let sql = if content.is_some() { CONTENT } else { METADATA };
        let query = sqlx::query_as::<_, (String, Option<String>, Option<String>)>(sql)
            .bind(id.as_str())
            .bind(patch.content_type.is_some())
            .bind(patch.content_type)
            .bind(patch.title.is_some())
            .bind(patch.title.flatten())
            .bind(patch.description.is_some())
            .bind(patch.description.flatten());
        let query = match content {
            Some((hash, text)) => query.bind(hash.as_str()).bind(text).bind(editor_id),
            None => query,
        };
        let row = query.fetch_optional(&self.pool).await?;

        Ok(
            row.map(|(content_type, title, description)| RouteAnnotations {
                content_type,
                title,
                description,
            }),
        )
    }

    /// Id is live route or content hash, never both. One statement, two primary key probes.
    pub async fn fetch_for_delivery(
        &self,
        id: &RouteId,
    ) -> Result<Option<DeliveryRecord>, sqlx::Error> {
        let row = sqlx::query_as::<_, (String, Option<String>, String, bool)>(
            r"
                SELECT c.content, r.content_type, r.target_hash, TRUE AS via_route
                FROM routes r
                JOIN content_blocks c ON c.hash_id = r.target_hash
                WHERE r.id = $1
            UNION ALL
                SELECT c.content, NULL::text, c.hash_id, FALSE AS via_route
                FROM content_blocks c
                WHERE c.hash_id = $1
            ",
        )
        .bind(id.as_str())
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|(content, content_type, target_hash, via_route)| {
            let (content_type, cache_mode) = if via_route {
                (
                    content_type.unwrap_or_else(|| DEFAULT_CONTENT_TYPE.to_owned()),
                    CacheMode::Mutable,
                )
            } else {
                (DEFAULT_CONTENT_TYPE.to_owned(), CacheMode::Immutable)
            };
            DeliveryRecord {
                content,
                content_type,
                cache_mode,
                target_hash,
            }
        }))
    }

    pub async fn history_count(&self, id: &RouteId) -> Result<i64, sqlx::Error> {
        let (count,) =
            sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM pointer_history WHERE route_id = $1")
                .bind(id.as_str())
                .fetch_one(&self.pool)
                .await?;
        Ok(count)
    }

    pub async fn is_admin(&self, id: &str) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM admins WHERE id = $1)")
            .bind(id)
            .fetch_one(&self.pool)
            .await
    }

    pub async fn promote(&self, id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("INSERT INTO admins VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn demote(&self, id: &str) -> Result<(), sqlx::Error> {
        sqlx::query("DELETE FROM admins WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn admins(&self) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar("SELECT id FROM admins ORDER BY id")
            .fetch_all(&self.pool)
            .await
    }

    pub async fn fetch_route_meta(&self, id: &RouteId) -> Result<Option<RouteMeta>, sqlx::Error> {
        let row = sqlx::query_as::<_, (String, String, Option<String>, Option<String>, Option<String>)>(
            "SELECT target_hash, content_type, title, description, owner_id FROM routes WHERE id = $1",
        )
        .bind(id.as_str())
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(
            |(target_hash, content_type, title, description, owner_id)| RouteMeta {
                target_hash,
                annotations: RouteAnnotations {
                    content_type,
                    title,
                    description,
                },
                owner_id,
            },
        ))
    }

    pub async fn fetch_route_detail_page(
        &self,
        id: &RouteId,
        fetch_limit: i64,
    ) -> Result<Option<RouteDetailPage>, sqlx::Error> {
        type Row = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<chrono::DateTime<chrono::Utc>>,
        );

        let rows = sqlx::query_as::<_, Row>(
            r"
            WITH route_meta AS (
                SELECT target_hash, content_type, title, description, owner_id
                FROM routes
                WHERE id = $1
            )
            SELECT rm.target_hash,
                   rm.content_type,
                   rm.title,
                   rm.description,
                   rm.owner_id,
                   totals.history_count,
                   history.id,
                   history.target_hash,
                   history.editor_id,
                   history.changed_at
            FROM route_meta rm
            CROSS JOIN LATERAL (
                SELECT COUNT(*) AS history_count
                FROM pointer_history
                WHERE route_id = $1
            ) totals
            LEFT JOIN LATERAL (
                SELECT id, target_hash, editor_id, changed_at
                FROM pointer_history
                WHERE route_id = $1
                ORDER BY changed_at DESC, id DESC
                LIMIT $2
            ) history ON TRUE
            ORDER BY history.changed_at DESC NULLS LAST, history.id DESC NULLS LAST
            ",
        )
        .bind(id.as_str())
        .bind(fetch_limit)
        .fetch_all(&self.pool)
        .await?;

        let Some((
            target_hash,
            content_type,
            title,
            description,
            owner_id,
            history_count,
            _,
            _,
            _,
            _,
        )) = rows.first()
        else {
            return Ok(None);
        };

        let meta = RouteMeta {
            target_hash: target_hash.clone(),
            annotations: RouteAnnotations {
                content_type: content_type.clone(),
                title: title.clone(),
                description: description.clone(),
            },
            owner_id: owner_id.clone(),
        };
        let history_count = *history_count;

        let history = rows
            .into_iter()
            .filter_map(
                |(_, _, _, _, _, _, id, target_hash, editor_id, changed_at)| {
                    Some(HistoryEntry {
                        id: id?,
                        target_hash: target_hash?,
                        editor_id: editor_id?,
                        changed_at: changed_at?,
                    })
                },
            )
            .collect();

        Ok(Some(RouteDetailPage {
            meta,
            history_count,
            history,
        }))
    }

    /// Newest first. `fetch_limit`: page plus one, which says whether more follows.
    pub async fn list_routes(
        &self,
        filter: &RouteFilter<'_>,
        fetch_limit: i64,
    ) -> Result<Vec<RouteSummary>, sqlx::Error> {
        type Row = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            chrono::DateTime<chrono::Utc>,
        );

        let mut query = QueryBuilder::new(
            "SELECT id, content_type, title, description, owner_id, updated_at
             FROM routes WHERE TRUE",
        );
        for owner in [filter.visible_to, filter.owner].into_iter().flatten() {
            query.push(" AND owner_id = ").push_bind(owner);
        }
        if let Some(text) = filter.text {
            let pattern = format!("%{}%", escape_like(text));
            query
                .push(" AND (title ILIKE ")
                .push_bind(pattern.clone())
                .push(" OR id LIKE ")
                .push_bind(pattern)
                .push(")");
        }
        if let Some((updated_at, id)) = filter.after {
            query
                .push(" AND (updated_at, id) < (")
                .push_bind(updated_at)
                .push(", ")
                .push_bind(id)
                .push(")");
        }
        query
            .push(" ORDER BY updated_at DESC, id DESC LIMIT ")
            .push_bind(fetch_limit);

        let rows: Vec<Row> = query.build_query_as().fetch_all(&self.pool).await?;
        Ok(rows
            .into_iter()
            .map(
                |(id, content_type, title, description, owner_id, updated_at)| RouteSummary {
                    id,
                    annotations: RouteAnnotations {
                        content_type,
                        title,
                        description,
                    },
                    owner_id,
                    updated_at,
                },
            )
            .collect())
    }

    /// Newest first. `after`, `fetch_limit`: as [`Self::list_routes`].
    pub async fn list_history_page(
        &self,
        id: &RouteId,
        after: Option<(chrono::DateTime<chrono::Utc>, i64)>,
        fetch_limit: i64,
    ) -> Result<Vec<HistoryEntry>, sqlx::Error> {
        type Row = (i64, String, String, chrono::DateTime<chrono::Utc>);

        let rows = if let Some((after_changed_at, after_id)) = after {
            sqlx::query_as::<_, Row>(
                r"
                SELECT id, target_hash, editor_id, changed_at
                FROM pointer_history
                WHERE route_id = $1
                  AND (changed_at, id) < ($2, $3)
                ORDER BY changed_at DESC, id DESC
                LIMIT $4
                ",
            )
            .bind(id.as_str())
            .bind(after_changed_at)
            .bind(after_id)
            .bind(fetch_limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, Row>(
                r"
                SELECT id, target_hash, editor_id, changed_at
                FROM pointer_history
                WHERE route_id = $1
                ORDER BY changed_at DESC, id DESC
                LIMIT $2
                ",
            )
            .bind(id.as_str())
            .bind(fetch_limit)
            .fetch_all(&self.pool)
            .await?
        };

        Ok(rows
            .into_iter()
            .map(|(id, target_hash, editor_id, changed_at)| HistoryEntry {
                id,
                target_hash,
                editor_id,
                changed_at,
            })
            .collect())
    }

    /// None unless hash is in this route's ledger.
    pub async fn fetch_version_content(
        &self,
        id: &RouteId,
        hash: &ContentHash,
    ) -> Result<Option<String>, sqlx::Error> {
        let row = sqlx::query_as::<_, (String,)>(
            r"
            SELECT c.content
            FROM pointer_history h
            JOIN content_blocks c ON c.hash_id = h.target_hash
            WHERE h.route_id = $1
              AND h.target_hash = $2
            LIMIT 1
            ",
        )
        .bind(id.as_str())
        .bind(hash.as_str())
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(|(content,)| content))
    }

    /// False unless hash is in this route's ledger. Current version is there already.
    pub async fn restore_version(
        &self,
        id: &RouteId,
        hash: &ContentHash,
        editor_id: &str,
    ) -> Result<bool, sqlx::Error> {
        let restored = sqlx::query(concat!(
            "WITH ",
            next_version!(
                "$2", "$3",
                if "EXISTS (SELECT FROM pointer_history WHERE route_id = $1 AND target_hash = $2)"
            ),
            " UPDATE routes SET target_hash = $2, updated_at = coalesce((SELECT changed_at FROM next), updated_at)
            FROM before WHERE routes.id = before.id",
        ))
        .bind(id.as_str())
        .bind(hash.as_str())
        .bind(editor_id)
        .execute(&self.pool)
        .await?;
        Ok(restored.rows_affected() > 0)
    }
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}
