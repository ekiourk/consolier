use async_trait::async_trait;
use consolier_core::{CallCtx, Connector, ConnectorError};
use consolier_spec::{Connection, SqlCall};
use serde_json::{Value, json};
use sqlx::{Column, Row, TypeInfo};

pub struct SqlConnector;

#[async_trait]
impl Connector for SqlConnector {
    fn kind(&self) -> &'static str {
        "sql"
    }

    async fn execute(&self, payload: Value, ctx: &CallCtx) -> Result<Value, ConnectorError> {
        let call: SqlCall =
            serde_json::from_value(payload).map_err(|e| ConnectorError::Failed(e.to_string()))?;
        let conn = ctx
            .connections
            .get(&call.conn)
            .ok_or_else(|| ConnectorError::Failed(format!("unknown connection {:?}", call.conn)))?;

        let work = async {
            match conn {
                Connection::Postgres { url } => postgres(url, &call).await,
                Connection::Sqlite { path } => sqlite(path, &call).await,
                _ => Err(format!(
                    "connection {:?} is not a sql connection",
                    call.conn
                )),
            }
        };
        let result = tokio::select! {
            r = work => r,
            _ = ctx.cancel.cancelled() => return Err(ConnectorError::Cancelled),
        };
        Ok(match result {
            Ok(rows) => json!({"success": true, "rows": rows, "row_count": rows.len()}),
            Err(e) => json!({"success": false, "error": e, "rows": []}),
        })
    }
}

async fn postgres(url: &str, call: &SqlCall) -> Result<Vec<Value>, String> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect(url)
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let mut q = sqlx::query(&call.query);
    for p in &call.params {
        q = match p {
            Value::Null => q.bind(None::<String>),
            Value::Bool(b) => q.bind(*b),
            Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
            Value::Number(n) => q.bind(n.as_f64()),
            Value::String(s) => q.bind(s.clone()),
            other => q.bind(other.clone()),
        };
    }
    let rows = q.fetch_all(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.iter().map(pg_row).collect())
}

fn pg_row(row: &sqlx::postgres::PgRow) -> Value {
    let mut out = serde_json::Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let name = col.type_info().name().to_uppercase();
        let v: Value = match name.as_str() {
            "BOOL" => opt(row.try_get::<Option<bool>, _>(i)),
            "INT2" => opt(row.try_get::<Option<i16>, _>(i)),
            "INT4" => opt(row.try_get::<Option<i32>, _>(i)),
            "INT8" | "OID" => opt(row.try_get::<Option<i64>, _>(i)),
            "FLOAT4" => opt(row.try_get::<Option<f32>, _>(i)),
            "FLOAT8" => opt(row.try_get::<Option<f64>, _>(i)),
            "JSON" | "JSONB" => opt(row.try_get::<Option<Value>, _>(i)),
            "UUID" => str_of(row.try_get::<Option<sqlx::types::Uuid>, _>(i)),
            "TIMESTAMPTZ" => str_of(
                row.try_get::<Option<sqlx::types::chrono::DateTime<sqlx::types::chrono::Utc>>, _>(
                    i,
                ),
            ),
            "TIMESTAMP" => str_of(row.try_get::<Option<sqlx::types::chrono::NaiveDateTime>, _>(i)),
            "DATE" => str_of(row.try_get::<Option<sqlx::types::chrono::NaiveDate>, _>(i)),
            "TIME" => str_of(row.try_get::<Option<sqlx::types::chrono::NaiveTime>, _>(i)),
            _ => match row.try_get::<Option<String>, _>(i) {
                Ok(v) => v.map(Value::String).unwrap_or(Value::Null),
                Err(_) => Value::String(format!("<{name}>")),
            },
        };
        out.insert(col.name().to_string(), v);
    }
    Value::Object(out)
}

async fn sqlite(path: &str, call: &SqlCall) -> Result<Vec<Value>, String> {
    let url = if path.starts_with("sqlite:") {
        path.to_string()
    } else {
        format!("sqlite:{path}")
    };
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let mut q = sqlx::query(&call.query);
    for p in &call.params {
        q = match p {
            Value::Null => q.bind(None::<String>),
            Value::Bool(b) => q.bind(*b),
            Value::Number(n) if n.is_i64() => q.bind(n.as_i64()),
            Value::Number(n) => q.bind(n.as_f64()),
            Value::String(s) => q.bind(s.clone()),
            other => q.bind(other.to_string()),
        };
    }
    let rows = q.fetch_all(&pool).await.map_err(|e| e.to_string())?;
    pool.close().await;
    Ok(rows.iter().map(sqlite_row).collect())
}

fn sqlite_row(row: &sqlx::sqlite::SqliteRow) -> Value {
    let mut out = serde_json::Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        // SQLite reports no declared type for expression columns; decode by value.
        let v: Value = if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
            v.map(Value::from).unwrap_or(Value::Null)
        } else if let Ok(v) = row.try_get::<Option<f64>, _>(i) {
            v.map(Value::from).unwrap_or(Value::Null)
        } else if let Ok(v) = row.try_get::<Option<String>, _>(i) {
            v.map(Value::from).unwrap_or(Value::Null)
        } else if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(i) {
            v.map(|b| Value::String(format!("<{} bytes>", b.len())))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        out.insert(col.name().to_string(), v);
    }
    Value::Object(out)
}

fn opt<T: Into<Value>>(r: Result<Option<T>, sqlx::Error>) -> Value {
    match r {
        Ok(Some(v)) => v.into(),
        Ok(None) => Value::Null,
        Err(e) => Value::String(format!("<decode error: {e}>")),
    }
}

fn str_of<T: ToString>(r: Result<Option<T>, sqlx::Error>) -> Value {
    match r {
        Ok(Some(v)) => Value::String(v.to_string()),
        Ok(None) => Value::Null,
        Err(e) => Value::String(format!("<decode error: {e}>")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use consolier_core::CallCtx;

    #[tokio::test]
    async fn sqlite_roundtrip() {
        let mut connections = indexmap::IndexMap::new();
        connections.insert(
            "db".to_string(),
            consolier_spec::Connection::Sqlite {
                path: "sqlite::memory:".into(),
            },
        );
        let ctx = CallCtx {
            cancel: tokio_util::sync::CancellationToken::new(),
            timeout: None,
            emit: None,
            connections,
            redact: Default::default(),
        };
        let payload = serde_json::json!({
            "conn": "db",
            "query": "select 1 as n, 'hi' as s, 2.5 as f, null as z",
            "params": [],
        });
        let out = SqlConnector.execute(payload, &ctx).await.unwrap();
        assert_eq!(out["success"], true);
        assert_eq!(out["rows"][0]["n"], 1);
        assert_eq!(out["rows"][0]["s"], "hi");
        assert_eq!(out["rows"][0]["f"], 2.5);
        assert_eq!(out["rows"][0]["z"], serde_json::Value::Null);
    }

    #[tokio::test]
    async fn sqlite_binds_params() {
        let mut connections = indexmap::IndexMap::new();
        connections.insert(
            "db".to_string(),
            consolier_spec::Connection::Sqlite {
                path: "sqlite::memory:".into(),
            },
        );
        let ctx = CallCtx {
            cancel: tokio_util::sync::CancellationToken::new(),
            timeout: None,
            emit: None,
            connections,
            redact: Default::default(),
        };
        let payload = serde_json::json!({
            "conn": "db",
            "query": "select ?1 as a, ?2 as b",
            "params": [42, "x"],
        });
        let out = SqlConnector.execute(payload, &ctx).await.unwrap();
        assert_eq!(out["rows"][0]["a"], 42);
        assert_eq!(out["rows"][0]["b"], "x");
    }
}
