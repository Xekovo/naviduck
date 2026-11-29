//! Ordinary-account ALL_* catalog queries; all names use the dialect's literal quoting.

use naviduck_db::metadata::{self, cell};
use naviduck_db::outline::{self, Outline, OutlineTable};
use naviduck_db::{ColumnInfo, DbResult, ObjectInfo, Relational};
use naviduck_model::object::{ObjectKind, Scope};

fn owner(r: &(impl Relational + ?Sized), scope: &Scope) -> String {
    scope
        .schema
        .as_deref()
        .map(|s| r.dialect().string_literal(s))
        .unwrap_or_else(|| "SYS_CONTEXT('USERENV','CURRENT_SCHEMA')".into())
}

fn type_text() -> &'static str {
    "CASE WHEN C.DATA_TYPE IN ('CHAR','VARCHAR2') THEN C.DATA_TYPE || '(' || \
       CASE WHEN C.CHAR_USED = 'C' THEN C.CHAR_LENGTH ELSE C.DATA_LENGTH END || \
       CASE WHEN C.CHAR_USED = 'C' THEN ' CHAR)' ELSE ' BYTE)' END \
     WHEN C.DATA_TYPE IN ('NCHAR','NVARCHAR2') THEN C.DATA_TYPE || '(' || C.CHAR_LENGTH || ')' \
     WHEN C.DATA_TYPE = 'RAW' THEN 'RAW(' || C.DATA_LENGTH || ')' \
     WHEN C.DATA_TYPE = 'NUMBER' AND C.DATA_PRECISION IS NOT NULL THEN \
       'NUMBER(' || C.DATA_PRECISION || ',' || NVL(C.DATA_SCALE,0) || ')' \
     ELSE C.DATA_TYPE END"
}

pub async fn list_databases<R: Relational + ?Sized>(r: &mut R) -> DbResult<Vec<String>> {
    metadata::first_column(r, "SELECT SYS_CONTEXT('USERENV','SERVICE_NAME') FROM DUAL").await
}

pub async fn list_schemas<R: Relational + ?Sized>(r: &mut R) -> DbResult<Vec<String>> {
    metadata::first_column(r, "SELECT USERNAME FROM ALL_USERS ORDER BY USERNAME").await
}

pub async fn list_objects<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    kind: ObjectKind,
) -> DbResult<Vec<ObjectInfo>> {
    let owner = owner(r, scope);
    let (sql, props): (String, &[&str]) = match kind {
        ObjectKind::Table | ObjectKind::View => {
            let (catalog, name) = if kind == ObjectKind::Table {
                ("ALL_TABLES", "TABLE_NAME")
            } else {
                ("ALL_VIEWS", "VIEW_NAME")
            };
            let rows = if kind == ObjectKind::Table {
                "T.NUM_ROWS"
            } else {
                "NULL"
            };
            (
                format!(
                    "SELECT T.{name}, {rows}, T.OWNER, C.COMMENTS FROM {catalog} T \
                LEFT JOIN ALL_TAB_COMMENTS C ON C.OWNER=T.OWNER AND C.TABLE_NAME=T.{name} \
                WHERE T.OWNER={owner} ORDER BY T.{name}"
                ),
                &["rows", "owner", "comment"],
            )
        }
        ObjectKind::Function => (
            format!(
                "SELECT OBJECT_NAME, OBJECT_TYPE, OWNER FROM ALL_PROCEDURES \
            WHERE OWNER={owner} AND OBJECT_TYPE IN ('FUNCTION','PROCEDURE') AND PROCEDURE_NAME IS NULL \
            ORDER BY OBJECT_NAME"
            ),
            &["type", "owner"],
        ),
        ObjectKind::Sequence => (
            format!(
                "SELECT SEQUENCE_NAME, LAST_NUMBER, SEQUENCE_OWNER FROM ALL_SEQUENCES \
            WHERE SEQUENCE_OWNER={owner} ORDER BY SEQUENCE_NAME"
            ),
            &["last_value", "owner"],
        ),
        ObjectKind::Index => (
            format!(
                "SELECT INDEX_NAME, TABLE_NAME, UNIQUENESS FROM ALL_INDEXES \
            WHERE OWNER={owner} ORDER BY INDEX_NAME"
            ),
            &["table", "uniqueness"],
        ),
        ObjectKind::Trigger => (
            format!(
                "SELECT TRIGGER_NAME, TABLE_NAME, STATUS, TRIGGER_TYPE || ' ' || TRIGGERING_EVENT \
            FROM ALL_TRIGGERS WHERE OWNER={owner} ORDER BY TRIGGER_NAME"
            ),
            &["table", "status", "event"],
        ),
        other => return Err(metadata::unsupported(other)),
    };
    let set = metadata::query(r, &sql).await?;
    Ok(metadata::objects(&set.rows, kind, props))
}

pub async fn object_ddl<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    kind: ObjectKind,
    name: &str,
) -> DbResult<String> {
    let owner = owner(r, scope);
    let quoted = r.dialect().string_literal(name);
    let typ = match kind {
        ObjectKind::Table => "'TABLE'".into(),
        ObjectKind::View => "'VIEW'".into(),
        ObjectKind::Sequence => "'SEQUENCE'".into(),
        ObjectKind::Index => "'INDEX'".into(),
        ObjectKind::Trigger => "'TRIGGER'".into(),
        ObjectKind::Function => format!(
            "(SELECT OBJECT_TYPE FROM ALL_PROCEDURES WHERE OWNER={owner} AND OBJECT_NAME={quoted} AND OBJECT_TYPE IN ('FUNCTION','PROCEDURE') AND PROCEDURE_NAME IS NULL)"
        ),
        other => return Err(metadata::unsupported(other)),
    };
    // The session has no short default call timeout: cold DBMS_METADATA can take >15s.
    let set = metadata::query(
        r,
        &format!("SELECT DBMS_METADATA.GET_DDL({typ}, {quoted}, {owner}) FROM DUAL"),
    )
    .await?;
    Ok(set.rows.first().map(|row| cell(row, 0)).unwrap_or_default())
}

pub async fn table_columns<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    table: &str,
) -> DbResult<Vec<ColumnInfo>> {
    let owner = owner(r, scope);
    let table = r.dialect().string_literal(table);
    let tt = type_text();
    let set = metadata::query(
        r,
        &format!(
            "SELECT C.COLUMN_NAME, {tt}, C.NULLABLE, \
        CASE WHEN EXISTS (SELECT 1 FROM ALL_CONSTRAINTS K JOIN ALL_CONS_COLUMNS KC \
        ON KC.OWNER=K.OWNER AND KC.CONSTRAINT_NAME=K.CONSTRAINT_NAME \
        WHERE K.CONSTRAINT_TYPE='P' AND K.OWNER=C.OWNER AND K.TABLE_NAME=C.TABLE_NAME \
        AND KC.COLUMN_NAME=C.COLUMN_NAME) THEN 'Y' ELSE 'N' END, C.DATA_DEFAULT, CO.COMMENTS \
        FROM ALL_TAB_COLUMNS C LEFT JOIN ALL_COL_COMMENTS CO ON CO.OWNER=C.OWNER \
        AND CO.TABLE_NAME=C.TABLE_NAME AND CO.COLUMN_NAME=C.COLUMN_NAME \
        WHERE C.OWNER={owner} AND C.TABLE_NAME={table} ORDER BY C.COLUMN_ID"
        ),
    )
    .await?;
    Ok(set
        .rows
        .iter()
        .map(|row| ColumnInfo {
            name: cell(row, 0),
            type_name: cell(row, 1),
            nullable: cell(row, 2) == "Y",
            primary_key: cell(row, 3) == "Y",
            default: row.get(4).cloned().flatten(),
            comment: row.get(5).cloned().flatten(),
        })
        .collect())
}

pub async fn table_children<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    table: &str,
) -> DbResult<naviduck_db::TableChildren> {
    let owner = owner(r, scope);
    let table = r.dialect().string_literal(table);
    metadata::children_from(r,
        format!("SELECT INDEX_NAME FROM ALL_INDEXES WHERE TABLE_OWNER={owner} AND TABLE_NAME={table} ORDER BY INDEX_NAME"),
        format!("SELECT CONSTRAINT_NAME FROM ALL_CONSTRAINTS WHERE OWNER={owner} AND TABLE_NAME={table} AND CONSTRAINT_TYPE='R' ORDER BY CONSTRAINT_NAME"),
        format!("SELECT TRIGGER_NAME FROM ALL_TRIGGERS WHERE TABLE_OWNER={owner} AND TABLE_NAME={table} ORDER BY TRIGGER_NAME")
    ).await
}

pub async fn foreign_keys<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    table: &str,
) -> DbResult<Vec<naviduck_db::ForeignKey>> {
    let owner = owner(r, scope);
    let table = r.dialect().string_literal(table);
    let set = metadata::query(r, &format!("SELECT CC.COLUMN_NAME, C.R_OWNER, RC.TABLE_NAME, RCC.COLUMN_NAME \
        FROM ALL_CONSTRAINTS C JOIN ALL_CONS_COLUMNS CC ON CC.OWNER=C.OWNER AND CC.CONSTRAINT_NAME=C.CONSTRAINT_NAME \
        JOIN ALL_CONSTRAINTS RC ON RC.OWNER=C.R_OWNER AND RC.CONSTRAINT_NAME=C.R_CONSTRAINT_NAME \
        JOIN ALL_CONS_COLUMNS RCC ON RCC.OWNER=RC.OWNER AND RCC.CONSTRAINT_NAME=RC.CONSTRAINT_NAME AND RCC.POSITION=CC.POSITION \
        WHERE C.CONSTRAINT_TYPE='R' AND C.OWNER={owner} AND C.TABLE_NAME={table} ORDER BY CC.CONSTRAINT_NAME, CC.POSITION")).await?;
    Ok(metadata::foreign_keys_from_rows(&set.rows))
}

pub async fn outline<R: Relational + ?Sized>(
    r: &mut R,
    scope: &Scope,
    system: bool,
) -> DbResult<Outline> {
    let owner = owner(r, scope);
    let mut tables: Vec<OutlineTable> = outline::rows(r.execute_read(&format!(
        "SELECT TABLE_NAME, 't' FROM ALL_TABLES WHERE OWNER={owner} UNION ALL SELECT VIEW_NAME, 'v' FROM ALL_VIEWS WHERE OWNER={owner} ORDER BY 1"
    )).await?).into_iter().map(|row| OutlineTable { name: row[0].clone(), view: row.get(1).map(String::as_str)==Some("v"), columns: Vec::new() }).collect();
    let tt = type_text();
    let columns = outline::rows(r.execute_read(&format!("SELECT TABLE_NAME, COLUMN_NAME, {tt} FROM ALL_TAB_COLUMNS C WHERE C.OWNER={owner} ORDER BY C.TABLE_NAME,C.COLUMN_ID")).await?);
    outline::group_columns(&mut tables, columns);
    let functions = metadata::first_column(r, &format!("SELECT OBJECT_NAME FROM ALL_PROCEDURES WHERE OWNER={owner} AND OBJECT_TYPE IN ('FUNCTION','PROCEDURE') AND PROCEDURE_NAME IS NULL ORDER BY OBJECT_NAME")).await?;
    let mut schemas = r.list_schemas().await?;
    if !system {
        let d = r.dialect();
        schemas.retain(|s| !d.is_system_schema(s));
    }
    Ok(Outline {
        tables,
        functions,
        schemas,
    })
}
