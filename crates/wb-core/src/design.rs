// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Tables as they are made: read whole from the database, changed by the
//! user, and written back as the statements that make the difference. Only
//! what was changed is touched; each database is written to in its own way.

use arrow_array::{Array, RecordBatch};
use arrow_schema::SchemaRef;
use serde::{Deserialize, Serialize};

use crate::driver::*;
use crate::format;
use crate::sql::{JOINT, Plain, Syntax, parted};
use crate::store::ColumnInfo;

/// Whose DDL is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Nucleus,
    #[serde(alias = "postgresql")]
    Postgres,
    Mysql,
    Mariadb,
    Sqlserver,
    Oracle,
}

/// What a designer may offer for a database.
#[derive(Clone, Debug, Serialize)]
pub struct Rules {
    pub kind: Kind,
    /// Columns that number themselves.
    pub identity: bool,
    /// A table's primary key can be changed once it is made.
    pub alter_key: bool,
    pub comments: bool,
    /// Several changes are made together or not at all.
    pub together: bool,
    pub types: Vec<&'static str>,
    /// Kinds of index; the first is the usual one.
    pub methods: Vec<&'static str>,
    pub on_delete: Vec<&'static str>,
    pub on_update: Vec<&'static str>,
    /// A relation can wait for the transaction's end, and it and a check can
    /// be there without what is there already having been looked at.
    pub late: bool,
    /// An index can hold for some of the rows only.
    pub partial: bool,
    pub create_schema: bool,
    pub create_database: bool,
    /// The kinds of view that can be made: `view`, `materialized`.
    pub views: Vec<&'static str>,
    /// A diagram can have tables of several schemas.
    pub plan_schemas: bool,
    /// One script can hold several schemas, each entered by name.
    pub several_schemas: bool,
    /// What a schema has beside tables.
    pub objects: &'static [crate::objects::Sort],
    /// Its triggers can be made and its routines listed.
    pub routines: Option<crate::routines::Abilities>,
    /// What it can run by the clock.
    pub schedules: Option<crate::schedules::Abilities>,
}

const ACTIONS: [&str; 5] = ["no action", "restrict", "cascade", "set null", "set default"];

impl Kind {
    fn mysql(self) -> bool {
        matches!(self, Self::Mysql | Self::Mariadb)
    }

    fn postgres(self) -> bool {
        matches!(self, Self::Nucleus | Self::Postgres)
    }

    pub fn rules(self) -> Rules {
        let types: &[&str] = match self {
            Self::Nucleus => &[
                "integer",
                "bigint",
                "smallint",
                "text",
                "boolean",
                "numeric(12,2)",
                "double precision",
                "real",
                "date",
                "time",
                "timestamp",
                "timestamptz",
                "interval",
                "uuid",
                "json",
                "bytea",
                "text[]",
                "integer[]",
            ],
            Self::Postgres => &[
                "integer",
                "bigint",
                "smallint",
                "text",
                "varchar(255)",
                "boolean",
                "numeric(12,2)",
                "double precision",
                "real",
                "date",
                "time",
                "timestamp",
                "timestamptz",
                "interval",
                "uuid",
                "jsonb",
                "json",
                "bytea",
                "inet",
                "text[]",
                "integer[]",
            ],
            Self::Mysql | Self::Mariadb => &[
                "int",
                "bigint",
                "smallint",
                "tinyint",
                "int unsigned",
                "bigint unsigned",
                "varchar(255)",
                "char(36)",
                "text",
                "longtext",
                "tinyint(1)",
                "decimal(12,2)",
                "double",
                "float",
                "date",
                "time",
                "datetime",
                "timestamp",
                "json",
                "blob",
                "enum('a','b')",
            ],
            Self::Sqlserver => &[
                "int",
                "bigint",
                "smallint",
                "tinyint",
                "bit",
                "nvarchar(255)",
                "nvarchar(max)",
                "varchar(255)",
                "decimal(12,2)",
                "float",
                "real",
                "date",
                "time",
                "datetime2",
                "datetimeoffset",
                "uniqueidentifier",
                "varbinary(max)",
            ],
            Self::Oracle => &[
                "NUMBER(10)",
                "NUMBER(19)",
                "NUMBER(12,2)",
                "VARCHAR2(255)",
                "NVARCHAR2(255)",
                "CHAR(36)",
                "CLOB",
                "DATE",
                "TIMESTAMP",
                "TIMESTAMP WITH TIME ZONE",
                "BINARY_DOUBLE",
                "BLOB",
                "RAW(16)",
            ],
        };
        let actions = |leave: &[&str]| ACTIONS.into_iter().filter(|a| !leave.contains(a)).collect::<Vec<_>>();
        Rules {
            kind: self,
            // Nucleus takes such a column, but asks for ids made elsewhere.
            identity: self != Self::Nucleus,
            alter_key: self != Self::Nucleus,
            comments: self != Self::Sqlserver,
            together: self.postgres() || self == Self::Sqlserver,
            several_schemas: self.mysql() || self == Self::Postgres,
            types: types.to_vec(),
            methods: match self {
                Self::Nucleus => vec!["btree", "json", "text"],
                Self::Postgres => vec!["btree", "hash", "gin", "gist", "brin"],
                _ => Vec::new(),
            },
            on_delete: match self {
                Self::Oracle => vec!["no action", "cascade", "set null"],
                Self::Sqlserver => actions(&["restrict"]),
                Self::Mysql | Self::Mariadb => actions(&["set default"]),
                _ => actions(&[]),
            },
            on_update: match self {
                Self::Oracle => Vec::new(),
                Self::Sqlserver => actions(&["restrict"]),
                Self::Mysql | Self::Mariadb => actions(&["set default"]),
                _ => actions(&[]),
            },
            late: self == Self::Postgres,
            partial: self == Self::Postgres,
            create_schema: matches!(self, Self::Postgres | Self::Sqlserver),
            create_database: !matches!(self, Self::Nucleus | Self::Oracle),
            views: match self {
                Self::Nucleus => vec!["materialized"],
                Self::Postgres | Self::Oracle => vec!["view", "materialized"],
                _ => vec!["view"],
            },
            // SQL Server has them, but a session of its driver stays in one.
            plan_schemas: !matches!(self, Self::Nucleus | Self::Sqlserver),
            objects: crate::objects::sorts(self),
            routines: crate::routines::abilities(self),
            schedules: crate::schedules::abilities(self),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Column {
    /// Its name in the database; none for a new one.
    pub was: Option<String>,
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    /// An expression, as SQL; empty for none.
    pub default: String,
    pub comment: String,
    /// Computed from the others, by this expression.
    pub generated: String,
    pub identity: bool,
    /// What else the database keeps about it, as SQL.
    pub extra: String,
    /// MariaDB keeps a check written beside a column with the column: it has
    /// to be said again when the column is changed. Its expression.
    pub check: String,
}

/// An index, or a unique constraint where the database tells them apart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub was: Option<String>,
    pub name: String,
    /// Columns; in parentheses an expression.
    pub columns: Vec<String>,
    pub unique: bool,
    pub method: String,
    pub constraint: bool,
    /// It holds for the rows that meet this; empty: for all.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub condition: String,
    /// It has more than the fields above say: it is kept or dropped, not
    /// changed.
    pub special: bool,
    pub definition: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub was: Option<String>,
    pub name: String,
    pub expression: String,
    /// Rows from before it may not meet it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reference {
    pub was: Option<String>,
    pub name: String,
    pub columns: Vec<String>,
    /// Empty: this table's own.
    pub to_schema: String,
    pub to: String,
    pub to_columns: Vec<String>,
    pub on_delete: String,
    pub on_update: String,
    /// When it is looked at: `deferrable`, at once unless a transaction asks
    /// otherwise; `deferred`, when it ends; empty, always at once.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub late: String,
    /// Rows from before it may refer to nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableDesign {
    pub was: Option<String>,
    pub name: String,
    /// On a diagram of several schemas: the one it is in, and was in; empty
    /// for the one the diagram is applied to.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub schema: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub was_schema: String,
    pub comment: String,
    pub columns: Vec<Column>,
    pub key_name: String,
    pub key: Vec<String>,
    pub indexes: Vec<Index>,
    pub checks: Vec<Check>,
    pub foreign_keys: Vec<Reference>,
}

/// What would be done, and what to think over first.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Script {
    pub statements: Vec<String>,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------- reading

/// Everything as text; NULL as an empty one.
struct Texts(Vec<Vec<String>>, usize);

impl Sink for Texts {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for row in 0..b.num_rows() {
            self.0.push(
                b.columns()
                    .iter()
                    .map(|a| {
                        let mut s = String::new();
                        if !a.is_null(row) {
                            format::cell(&mut s, a, row, 1 << 20);
                        }
                        s
                    })
                    .collect(),
            );
        }
        Ok(if self.0.len() < self.1 { Flow::More } else { Flow::Stop })
    }
}

pub(crate) fn texts(s: &mut dyn Session, sql: &str) -> Result<Vec<Vec<String>>, Failure> {
    some_texts(s, sql, usize::MAX)
}

/// No more than `most` rows, or a few.
pub(crate) fn some_texts(s: &mut dyn Session, sql: &str, most: usize) -> Result<Vec<Vec<String>>, Failure> {
    let mut t = Texts(Vec::new(), most);
    s.run(sql, &mut t)?;
    t.0.truncate(most);
    Ok(t.0)
}

/// MySQL tells a check as the inside of a text; MariaDB as it is.
fn unescaped(s: &str) -> String {
    let (mut out, mut chars) = (String::new(), s.chars());
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

/// The elements of `{a,"b,c"}`.
fn elements(array: &str) -> Vec<String> {
    let inner = array.strip_prefix('{').and_then(|a| a.strip_suffix('}')).unwrap_or(array);
    let (mut out, mut one, mut quoted, mut chars) = (Vec::new(), String::new(), false, inner.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => one.extend(chars.next()),
            ',' if !quoted => out.push(std::mem::take(&mut one)),
            c => one.push(c),
        }
    }
    if !inner.is_empty() {
        out.push(one);
    }
    out
}

/// The questions, each answered in the same columns by every database:
/// tables (name, comment); columns (table, name, type, nullable, default,
/// comment, generated, identity, extra); keys (table, name, p/u/i, unique,
/// method, column, special, definition); checks (table, name, expression);
/// foreign keys (table, name, column, schema, table, column, on delete, on
/// update). A yes is `y`.
struct Questions {
    tables: &'static str,
    columns: &'static str,
    keys: &'static str,
    checks: &'static str,
    foreign: &'static str,
}

const POSTGRES: Questions = Questions {
    tables: "SELECT c.relname::text, obj_description(c.oid, 'pg_class') FROM pg_class c \
        WHERE c.relkind IN ('r', 'p') AND c.relnamespace = quote_ident(current_schema())::regnamespace ORDER BY 1",
    columns: "SELECT c.relname::text, a.attname::text, format_type(a.atttypid, a.atttypmod), \
        CASE WHEN a.attnotnull THEN '' ELSE 'y' END, \
        CASE WHEN a.attgenerated = '' THEN pg_get_expr(d.adbin, d.adrelid) END, \
        col_description(c.oid, a.attnum), \
        CASE WHEN a.attgenerated <> '' THEN pg_get_expr(d.adbin, d.adrelid) END, \
        CASE WHEN a.attidentity <> '' THEN 'y' ELSE '' END, '' \
        FROM pg_class c JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
        LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum \
        WHERE c.relkind IN ('r', 'p') AND c.relnamespace = quote_ident(current_schema())::regnamespace \
        ORDER BY c.relname, a.attnum",
    keys: "SELECT c.relname::text, x.relname::text, coalesce(k.contype::text, 'i'), \
        CASE WHEN i.indisunique THEN 'y' ELSE '' END, m.amname::text, \
        coalesce(a.attname::text, '(' || pg_get_indexdef(i.indexrelid, n, true) || ')'), \
        CASE WHEN i.indnatts <> i.indnkeyatts \
          OR EXISTS (SELECT 1 FROM generate_series(0, i.indnkeyatts - 1) o JOIN pg_opclass p ON p.oid = i.indclass[o] \
                     WHERE i.indoption[o] <> 0 OR NOT p.opcdefault) THEN 'y' ELSE '' END, \
        pg_get_indexdef(i.indexrelid), coalesce(pg_get_expr(i.indpred, i.indrelid, true), '') \
        FROM pg_index i JOIN pg_class c ON c.oid = i.indrelid JOIN pg_class x ON x.oid = i.indexrelid \
        JOIN pg_am m ON m.oid = x.relam \
        LEFT JOIN pg_constraint k ON k.conindid = i.indexrelid AND k.contype IN ('p', 'u') AND k.conrelid = c.oid \
        CROSS JOIN LATERAL generate_series(1, i.indnkeyatts) n \
        LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = i.indkey[n - 1] AND i.indkey[n - 1] <> 0 \
        WHERE c.relnamespace = quote_ident(current_schema())::regnamespace \
          AND NOT EXISTS (SELECT 1 FROM pg_constraint e WHERE e.conindid = i.indexrelid AND e.contype = 'x') \
        ORDER BY 1, 2, n",
    checks: "SELECT c.relname::text, k.conname::text, pg_get_expr(k.conbin, k.conrelid, true), \
        CASE WHEN k.convalidated THEN '' ELSE 'y' END FROM pg_constraint k \
        JOIN pg_class c ON c.oid = k.conrelid WHERE k.contype = 'c' \
        AND c.relnamespace = quote_ident(current_schema())::regnamespace ORDER BY 1, 2",
    foreign: "SELECT c.relname::text, k.conname::text, a.attname::text, \
        CASE WHEN f.relnamespace = c.relnamespace THEN '' ELSE (SELECT x.nspname::text FROM pg_namespace x WHERE x.oid = f.relnamespace) END, \
        f.relname::text, b.attname::text, k.confdeltype::text, k.confupdtype::text, \
        CASE WHEN k.condeferred THEN 'deferred' WHEN k.condeferrable THEN 'deferrable' ELSE '' END, \
        CASE WHEN k.convalidated THEN '' ELSE 'y' END \
        FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid JOIN pg_class f ON f.oid = k.confrelid \
        CROSS JOIN LATERAL generate_series(1, array_length(k.conkey, 1)) n \
        JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.conkey[n] \
        JOIN pg_attribute b ON b.attrelid = f.oid AND b.attnum = k.confkey[n] \
        WHERE k.contype = 'f' AND c.relnamespace = quote_ident(current_schema())::regnamespace ORDER BY 1, 2, n",
};

const NUCLEUS: Questions = Questions {
    tables: "SELECT name, comment FROM nc_catalog.tables WHERE name NOT IN \
        (SELECT name FROM nc_catalog.definitions WHERE kind = 'materialized view') ORDER BY name",
    columns: "SELECT table_name, name, type, CASE WHEN nullable THEN 'y' ELSE '' END, default_expr, comment, \
        generation_expr, '', '' FROM nc_catalog.columns ORDER BY table_name, position",
    // One row an index; its columns are an array.
    keys: "SELECT table_name, name, CASE WHEN is_primary THEN 'p' ELSE 'i' END, \
        CASE WHEN is_unique THEN 'y' ELSE '' END, method, columns, orderings, opclasses, options \
        FROM nc_catalog.indexes ORDER BY table_name, name",
    checks: "SELECT table_name, name, definition FROM nc_catalog.constraints WHERE kind = 'check' ORDER BY table_name, name",
    foreign: "SELECT table_name, name, columns, '', referenced_table, referenced_columns, on_delete, on_update \
        FROM nc_catalog.foreign_keys ORDER BY table_name, name",
};

/// From 0.5.0, which has more schemas than one: those of the one in use.
const NUCLEUS_SCHEMAS: Questions = Questions {
    tables: "SELECT name, comment FROM nc_catalog.tables t WHERE schema_name = current_schema() AND NOT EXISTS \
        (SELECT 1 FROM nc_catalog.definitions d WHERE d.kind = 'materialized view' AND d.name = t.name \
           AND d.schema_name = t.schema_name) ORDER BY name",
    columns: "SELECT table_name, name, type, CASE WHEN nullable THEN 'y' ELSE '' END, default_expr, comment, \
        generation_expr, '', '' FROM nc_catalog.columns WHERE schema_name = current_schema() ORDER BY table_name, position",
    keys: "SELECT table_name, name, CASE WHEN is_primary THEN 'p' ELSE 'i' END, \
        CASE WHEN is_unique THEN 'y' ELSE '' END, method, columns, orderings, opclasses, options, predicate \
        FROM nc_catalog.indexes WHERE schema_name = current_schema() ORDER BY table_name, name",
    checks: "SELECT table_name, name, definition, CASE WHEN is_validated THEN '' ELSE 'y' END \
        FROM nc_catalog.constraints \
        WHERE kind = 'check' AND schema_name = current_schema() ORDER BY table_name, name",
    foreign: "SELECT table_name, name, columns, \
          CASE WHEN referenced_schema = current_schema() THEN '' ELSE referenced_schema END, \
          referenced_table, referenced_columns, on_delete, on_update, \
          CASE WHEN is_deferred THEN 'deferred' WHEN is_deferrable THEN 'deferrable' ELSE '' END, \
          CASE WHEN is_validated THEN '' ELSE 'y' END \
        FROM nc_catalog.foreign_keys WHERE schema_name = current_schema() ORDER BY table_name, name",
};

const MYSQL: Questions = Questions {
    tables: "SELECT TABLE_NAME, TABLE_COMMENT FROM information_schema.TABLES \
        WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE = 'BASE TABLE' ORDER BY 1",
    columns: "SELECT c.TABLE_NAME, c.COLUMN_NAME, c.COLUMN_TYPE, IF(c.IS_NULLABLE = 'YES', 'y', ''), \
        c.COLUMN_DEFAULT, c.COLUMN_COMMENT, c.GENERATION_EXPRESSION, \
        IF(c.EXTRA LIKE '%auto_increment%', 'y', ''), c.EXTRA, \
        IF(c.COLLATION_NAME <> t.TABLE_COLLATION, c.COLLATION_NAME, ''), c.COLUMN_DEFAULT IS NULL \
        FROM information_schema.COLUMNS c JOIN information_schema.TABLES t \
          ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME AND t.TABLE_TYPE = 'BASE TABLE' \
        WHERE c.TABLE_SCHEMA = DATABASE() ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION",
    keys: "SELECT TABLE_NAME, INDEX_NAME, IF(INDEX_NAME = 'PRIMARY', 'p', 'i'), IF(NON_UNIQUE = 0, 'y', ''), \
        '', COALESCE(COLUMN_NAME, CONCAT('(', EXPRESSION, ')')), \
        IF(SUB_PART IS NOT NULL OR COLLATION = 'D' OR COLUMN_NAME IS NULL OR INDEX_TYPE NOT IN ('BTREE', 'HASH'), 'y', ''), \
        INDEX_TYPE FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() \
        ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX",
    checks: "SELECT t.TABLE_NAME, c.CONSTRAINT_NAME, c.CHECK_CLAUSE FROM information_schema.CHECK_CONSTRAINTS c \
        JOIN information_schema.TABLE_CONSTRAINTS t ON t.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA \
          AND t.CONSTRAINT_NAME = c.CONSTRAINT_NAME AND t.CONSTRAINT_TYPE = 'CHECK' \
        WHERE c.CONSTRAINT_SCHEMA = DATABASE() ORDER BY 1, 2",
    foreign: "SELECT k.TABLE_NAME, k.CONSTRAINT_NAME, k.COLUMN_NAME, \
        IF(k.REFERENCED_TABLE_SCHEMA = k.TABLE_SCHEMA, '', k.REFERENCED_TABLE_SCHEMA), \
        k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME, r.DELETE_RULE, r.UPDATE_RULE \
        FROM information_schema.KEY_COLUMN_USAGE k JOIN information_schema.REFERENTIAL_CONSTRAINTS r \
          ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME \
          AND r.TABLE_NAME = k.TABLE_NAME \
        WHERE k.TABLE_SCHEMA = DATABASE() AND k.REFERENCED_TABLE_NAME IS NOT NULL \
        ORDER BY 1, 2, k.ORDINAL_POSITION",
};

/// Named as their columns.
const OWN_CHECKS: &str = "SELECT TABLE_NAME, CONSTRAINT_NAME, CHECK_CLAUSE FROM information_schema.CHECK_CONSTRAINTS \
    WHERE CONSTRAINT_SCHEMA = DATABASE() AND LEVEL = 'Column'";

const MARIADB: Questions = Questions {
    keys: "SELECT TABLE_NAME, INDEX_NAME, IF(INDEX_NAME = 'PRIMARY', 'p', 'i'), IF(NON_UNIQUE = 0, 'y', ''), \
        '', COLUMN_NAME, \
        IF(SUB_PART IS NOT NULL OR COLLATION = 'D' OR INDEX_TYPE NOT IN ('BTREE', 'HASH'), 'y', ''), \
        INDEX_TYPE FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = DATABASE() \
        ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX",
    // Those of level Column are read by [`OWN_CHECKS`].
    checks: "SELECT TABLE_NAME, CONSTRAINT_NAME, CHECK_CLAUSE FROM information_schema.CHECK_CONSTRAINTS \
        WHERE CONSTRAINT_SCHEMA = DATABASE() AND LEVEL = 'Table' ORDER BY 1, 2",
    ..MYSQL
};

// To sort definitions of any length it asks for more memory than a small
// server has, and waits for it for 25 seconds: without hashes it needs little.
const SQLSERVER: Questions = Questions {
    tables: "SELECT name, '' FROM sys.tables WHERE schema_id = SCHEMA_ID() AND is_ms_shipped = 0 ORDER BY 1",
    columns: "SELECT t.name, c.name, TYPE_NAME(c.user_type_id) + CASE \
          WHEN y.name IN ('varchar', 'char', 'varbinary', 'binary') THEN \
            '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length AS varchar(10)) END + ')' \
          WHEN y.name IN ('nvarchar', 'nchar') THEN \
            '(' + CASE WHEN c.max_length = -1 THEN 'max' ELSE CAST(c.max_length / 2 AS varchar(10)) END + ')' \
          WHEN y.name IN ('decimal', 'numeric') THEN \
            '(' + CAST(c.precision AS varchar(10)) + ',' + CAST(c.scale AS varchar(10)) + ')' \
          WHEN y.name IN ('datetime2', 'datetimeoffset', 'time') AND c.scale <> 7 THEN \
            '(' + CAST(c.scale AS varchar(10)) + ')' ELSE '' END, \
        CASE WHEN c.is_nullable = 1 THEN 'y' ELSE '' END, d.definition, '', g.definition, \
        CASE WHEN c.is_identity = 1 THEN 'y' ELSE '' END, d.name \
        FROM sys.tables t JOIN sys.columns c ON c.object_id = t.object_id \
        LEFT JOIN sys.types y ON y.user_type_id = c.user_type_id \
        LEFT JOIN sys.default_constraints d ON d.object_id = c.default_object_id \
        LEFT JOIN sys.computed_columns g ON g.object_id = c.object_id AND g.column_id = c.column_id \
        WHERE t.schema_id = SCHEMA_ID() AND t.is_ms_shipped = 0 ORDER BY t.name, c.column_id OPTION (LOOP JOIN, MAXDOP 1)",
    keys: "SELECT t.name, i.name, CASE WHEN i.is_primary_key = 1 THEN 'p' WHEN i.is_unique_constraint = 1 THEN 'u' ELSE 'i' END, \
        CASE WHEN i.is_unique = 1 THEN 'y' ELSE '' END, '', c.name, \
        CASE WHEN i.has_filter = 1 OR i.type NOT IN (1, 2) OR (i.type = 1 AND i.is_primary_key = 0) OR k.is_descending_key = 1 \
          OR EXISTS (SELECT 1 FROM sys.index_columns n WHERE n.object_id = i.object_id AND n.index_id = i.index_id \
                     AND n.is_included_column = 1) THEN 'y' ELSE '' END, i.type_desc \
        FROM sys.tables t JOIN sys.indexes i ON i.object_id = t.object_id AND i.name IS NOT NULL \
        JOIN sys.index_columns k ON k.object_id = i.object_id AND k.index_id = i.index_id AND k.is_included_column = 0 \
        JOIN sys.columns c ON c.object_id = k.object_id AND c.column_id = k.column_id \
        WHERE t.schema_id = SCHEMA_ID() AND t.is_ms_shipped = 0 ORDER BY t.name, i.name, k.key_ordinal OPTION (LOOP JOIN, MAXDOP 1)",
    checks: "SELECT t.name, k.name, k.definition FROM sys.check_constraints k JOIN sys.tables t \
        ON t.object_id = k.parent_object_id WHERE t.schema_id = SCHEMA_ID() ORDER BY 1, 2 OPTION (LOOP JOIN, MAXDOP 1)",
    foreign: "SELECT t.name, k.name, a.name, CASE WHEN r.schema_id = t.schema_id THEN '' ELSE SCHEMA_NAME(r.schema_id) END, \
        r.name, b.name, REPLACE(k.delete_referential_action_desc, '_', ' '), \
        REPLACE(k.update_referential_action_desc, '_', ' ') \
        FROM sys.foreign_keys k JOIN sys.tables t ON t.object_id = k.parent_object_id \
        JOIN sys.tables r ON r.object_id = k.referenced_object_id \
        JOIN sys.foreign_key_columns c ON c.constraint_object_id = k.object_id \
        JOIN sys.columns a ON a.object_id = c.parent_object_id AND a.column_id = c.parent_column_id \
        JOIN sys.columns b ON b.object_id = c.referenced_object_id AND b.column_id = c.referenced_column_id \
        WHERE t.schema_id = SCHEMA_ID() ORDER BY t.name, k.name, c.constraint_column_id OPTION (LOOP JOIN, MAXDOP 1)",
};

const ORACLE: Questions = Questions {
    tables: "SELECT t.table_name, c.comments FROM all_tables t LEFT JOIN all_tab_comments c \
        ON c.owner = t.owner AND c.table_name = t.table_name \
        WHERE t.owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND t.nested = 'NO' AND t.secondary = 'N' ORDER BY 1",
    columns: "SELECT c.table_name, c.column_name, CASE \
          WHEN c.data_type IN ('VARCHAR2', 'CHAR') THEN c.data_type || '(' || c.char_length || CASE c.char_used WHEN 'C' THEN ' CHAR' END || ')' \
          WHEN c.data_type IN ('NVARCHAR2', 'NCHAR') THEN c.data_type || '(' || c.char_length || ')' \
          WHEN c.data_type = 'RAW' THEN 'RAW(' || c.data_length || ')' \
          WHEN c.data_type = 'NUMBER' AND c.data_precision IS NOT NULL THEN 'NUMBER(' || c.data_precision \
            || CASE WHEN c.data_scale <> 0 THEN ',' || c.data_scale END || ')' \
          WHEN c.data_type = 'NUMBER' AND c.data_scale = 0 THEN 'INTEGER' \
          ELSE c.data_type END, \
        CASE c.nullable WHEN 'Y' THEN 'y' END, c.data_default, m.comments, c.virtual_column, c.identity_column, '' \
        FROM all_tab_cols c JOIN all_tables t ON t.owner = c.owner AND t.table_name = c.table_name \
        LEFT JOIN all_col_comments m ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name \
        WHERE c.owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND c.hidden_column = 'NO' \
          AND t.nested = 'NO' AND t.secondary = 'N' ORDER BY c.table_name, c.column_id",
    keys: "SELECT i.table_name, coalesce(k.constraint_name, i.index_name), coalesce(LOWER(k.constraint_type), 'i'), \
        CASE i.uniqueness WHEN 'UNIQUE' THEN 'y' END, '', c.column_name, \
        CASE WHEN i.index_type <> 'NORMAL' OR c.descend = 'DESC' THEN 'y' END, i.index_type \
        FROM all_indexes i JOIN all_ind_columns c ON c.index_owner = i.owner AND c.index_name = i.index_name \
        LEFT JOIN all_constraints k ON k.owner = i.table_owner AND k.table_name = i.table_name \
          AND k.index_name = i.index_name AND k.constraint_type IN ('P', 'U') \
        WHERE i.table_owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND i.index_type <> 'LOB' \
        ORDER BY i.table_name, 2, c.column_position",
    // NOT NULL is one too, by a name of its own.
    checks: "SELECT table_name, constraint_name, search_condition_vc FROM all_constraints \
        WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND constraint_type = 'C' \
          AND NOT (generated = 'GENERATED NAME' AND search_condition_vc LIKE '% IS NOT NULL') \
          AND table_name NOT LIKE 'BIN$%' ORDER BY 1, 2",
    foreign: "SELECT k.table_name, k.constraint_name, a.column_name, CASE WHEN r.owner <> k.owner THEN r.owner END, \
        r.table_name, b.column_name, k.delete_rule, 'NO ACTION' \
        FROM all_constraints k JOIN all_constraints r ON r.owner = k.r_owner AND r.constraint_name = k.r_constraint_name \
        JOIN all_cons_columns a ON a.owner = k.owner AND a.constraint_name = k.constraint_name \
        JOIN all_cons_columns b ON b.owner = r.owner AND b.constraint_name = r.constraint_name AND b.position = a.position \
        WHERE k.owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND k.constraint_type = 'R' \
        ORDER BY 1, 2, a.position",
};

fn action(a: &str) -> String {
    match a {
        "a" => "no action",
        "r" => "restrict",
        "c" => "cascade",
        "n" => "set null",
        "d" => "set default",
        a => return a.to_ascii_lowercase(),
    }
    .into()
}

/// Whether one pair of parentheses holds all of it.
fn wrapped(e: &str) -> bool {
    let (mut depth, mut text) = (0, false);
    for (i, c) in e.char_indices() {
        match c {
            '\'' => text = !text,
            '(' if !text => depth += 1,
            ')' if !text => {
                depth -= 1;
                if depth == 0 {
                    return i + 1 == e.len();
                }
            }
            _ if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

fn bare(e: &str) -> String {
    let mut e = e.trim();
    while wrapped(e) {
        e = e[1..e.len() - 1].trim();
    }
    e.into()
}

/// How MySQL's catalog gives a default, as one would write it.
fn mysql_default(kind: Kind, r: &[String]) -> String {
    let (ty, default, extra, none) = (r[2].to_ascii_lowercase(), &r[4], r[8].to_ascii_lowercase(), &r[10]);
    if none == "1" || none == "true" || !r[6].is_empty() || (kind == Kind::Mariadb && default == "NULL") {
        return String::new();
    }
    if kind == Kind::Mariadb {
        return default.clone();
    }
    let number =
        ["int", "decimal", "numeric", "float", "double", "bit", "year"].iter().any(|t| ty.contains(t))
            && !ty.starts_with("enum")
            && !ty.starts_with("set");
    if extra.contains("default_generated") {
        let e = unescaped(default);
        if e.to_ascii_uppercase().starts_with("CURRENT_TIMESTAMP") { e } else { format!("({})", bare(&e)) }
    } else if number {
        default.clone()
    } else {
        format!("'{}'", default.replace('\\', "\\\\").replace('\'', "''"))
    }
}

/// Whether it has more schemas than one: a nucleus before 0.5.0 has not.
pub(crate) fn several(s: &dyn Session) -> bool {
    s.caps().design.is_some_and(|d| d.plan_schemas)
}

/// What a relation says of when it is looked at.
fn late(when: &str) -> &'static str {
    match when {
        "deferrable" => " DEFERRABLE INITIALLY IMMEDIATE",
        "deferred" => " DEFERRABLE INITIALLY DEFERRED",
        _ => "",
    }
}

fn questions(s: &dyn Session, kind: Kind) -> Questions {
    match kind {
        Kind::Nucleus if several(s) => NUCLEUS_SCHEMAS,
        Kind::Nucleus => NUCLEUS,
        Kind::Postgres => POSTGRES,
        Kind::Mysql => MYSQL,
        Kind::Mariadb => MARIADB,
        Kind::Sqlserver => SQLSERVER,
        Kind::Oracle => ORACLE,
    }
}

/// Only the names of the tables [`read`] gives.
pub(crate) fn names(s: &mut dyn Session, kind: Kind) -> Result<Vec<String>, Failure> {
    let q = questions(s, kind);
    Ok(texts(s, q.tables)?.into_iter().map(|mut r| r.remove(0)).collect())
}

/// Whether it failed since another session changed or dropped what was just
/// being looked at.
fn changed_meanwhile(kind: Kind, e: &Failure) -> bool {
    let says = |all: &[&str]| all.iter().any(|x| e.message.contains(x));
    match kind {
        Kind::Nucleus => false,
        // Its functions see what is there now, not what the query's snapshot
        // has: internal errors, which name no more than a number.
        Kind::Postgres => {
            matches!(&*e.code, "42P01" | "42703" | "42704" | "42883")
                || e.code == "XX000"
                    && says(&["could not open relation", "cache lookup failed", "could not find tuple"])
        }
        Kind::Mysql | Kind::Mariadb => {
            matches!(&*e.code, "42S02" | "40001") || says(&["definition has changed", "doesn't exist"])
        }
        // An object that is not there; chosen as a deadlock's victim.
        Kind::Sqlserver => matches!(&*e.code, "S0002" | "42S02" | "40001"),
        Kind::Oracle => says(&["ORA-08103", "ORA-00942", "ORA-04043", "ORA-01466"]),
    }
}

/// `ask`, again when others changed something meanwhile: what it asks for is
/// not of one moment, and with luck they are done by then.
pub(crate) fn steady<T>(
    s: &mut dyn Session,
    kind: Kind,
    mut ask: impl FnMut(&mut dyn Session) -> Result<T, Failure>,
) -> Result<T, Failure> {
    for n in 0..7 {
        match ask(s) {
            Err(e) if !e.lost && s.txn() != Txn::Failed && changed_meanwhile(kind, &e) => {
                std::thread::sleep(std::time::Duration::from_millis(5 << n));
            }
            r => return r,
        }
    }
    ask(s)
}

const WITHOUT_COLUMNS: &str = "SELECT c.relname::text FROM pg_class c \
    WHERE c.relnamespace = quote_ident(current_schema())::regnamespace AND c.relkind IN ('r', 'p') \
    AND NOT EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped)";

/// The tables of the schema names are looked up in.
pub fn read(s: &mut dyn Session, kind: Kind) -> Result<Vec<TableDesign>, Failure> {
    let mut all = steady(s, kind, |s| read_once(s, kind))?;
    let bare = |all: &[TableDesign]| all.iter().any(|t| t.columns.is_empty());
    // Listed, but gone before the columns were asked for; it may have been
    // made again since.
    if bare(&all) {
        all = steady(s, kind, |s| read_once(s, kind))?;
    }
    if bare(&all) {
        // PostgreSQL has tables that are so for good.
        let really = match kind {
            Kind::Postgres => texts(s, WITHOUT_COLUMNS)?.concat(),
            _ => Vec::new(),
        };
        all.retain(|t| !t.columns.is_empty() || really.contains(&t.name));
    }
    Ok(all)
}

fn read_once(s: &mut dyn Session, kind: Kind) -> Result<Vec<TableDesign>, Failure> {
    let q = questions(s, kind);
    let mut tables: Vec<TableDesign> = texts(s, q.tables)?
        .into_iter()
        .map(|r| TableDesign {
            was: Some(r[0].clone()),
            name: r[0].clone(),
            comment: r[1].clone(),
            ..TableDesign::default()
        })
        .collect();
    let places: std::collections::HashMap<String, usize> =
        tables.iter().enumerate().map(|(i, t)| (t.name.clone(), i)).collect();
    let at = |name: &str| places.get(name).copied();
    for r in texts(s, q.columns)? {
        let Some(t) = at(&r[0]) else { continue };
        let mut c = Column {
            was: Some(r[1].clone()),
            name: r[1].clone(),
            type_name: r[2].clone(),
            nullable: r[3] == "y",
            default: r[4].trim().into(),
            comment: r[5].clone(),
            generated: bare(&r[6]),
            identity: r[7] == "y",
            extra: r[8].clone(),
            check: String::new(),
        };
        match kind {
            Kind::Mysql | Kind::Mariadb => {
                c.default = mysql_default(kind, &r);
                c.generated = bare(&if kind == Kind::Mysql { unescaped(&r[6]) } else { r[6].clone() });
                let e = r[8].to_ascii_lowercase();
                let mut extra = Vec::new();
                if !r[9].is_empty() {
                    extra.push(format!("COLLATE {}", r[9]));
                }
                if !c.generated.is_empty() {
                    extra.push(if e.contains("stored") { "STORED" } else { "VIRTUAL" }.into());
                } else if let Some(i) = e.find("on update") {
                    extra.push(format!("ON UPDATE {}", r[8][i + 9..].trim()));
                }
                c.extra = extra.join(" ");
            }
            Kind::Sqlserver => c.default = bare(&c.default),
            Kind::Oracle => {
                c.identity = r[7] == "YES";
                if r[6] == "YES" {
                    c.generated = bare(&std::mem::take(&mut c.default));
                } else {
                    c.generated.clear();
                }
                if c.identity || c.default.eq_ignore_ascii_case("null") {
                    c.default.clear();
                }
            }
            _ => {}
        }
        tables[t].columns.push(c);
    }
    let definitions = if kind == Kind::Nucleus {
        let of = if several(s) { "AND schema_name = current_schema()" } else { "" };
        texts(s, &format!("SELECT name, definition FROM nc_catalog.definitions WHERE kind = 'index' {of}"))?
    } else {
        Vec::new()
    };
    for r in texts(s, q.keys)? {
        let Some(t) = at(&r[0]) else { continue };
        let t = &mut tables[t];
        // Nucleus gives all of an index's columns at once.
        let columns = if kind == Kind::Nucleus { elements(&r[5]) } else { vec![r[5].clone()] };
        if r[2] == "p" {
            t.key_name = r[1].clone();
            t.key.extend(columns);
            continue;
        }
        let special = if kind == Kind::Nucleus {
            [&r[6], &r[7]].iter().any(|a| elements(a).iter().any(|e| !e.is_empty() && e != "NULL"))
                || !matches!(&*r[8], "" | "{}" | "{analyzer=simple}")
        } else {
            r[6] == "y"
        };
        match t.indexes.last_mut() {
            Some(i) if i.name == r[1] => {
                i.columns.extend(columns);
                i.special |= special;
            }
            _ => t.indexes.push(Index {
                was: Some(r[1].clone()),
                name: r[1].clone(),
                columns,
                unique: r[3] == "y",
                method: r[4].clone(),
                constraint: r[2] == "u",
                condition: match kind {
                    Kind::Postgres => r.get(8),
                    Kind::Nucleus => r.get(9),
                    _ => None,
                }
                .cloned()
                .unwrap_or_default(),
                special,
                definition: match kind {
                    Kind::Nucleus => {
                        definitions.iter().find(|d| d[0] == r[1]).map(|d| d[1].clone()).unwrap_or_default()
                    }
                    _ => r[7].clone(),
                },
            }),
        }
    }
    for r in texts(s, q.checks)? {
        let Some(t) = at(&r[0]) else { continue };
        let e = r[2].strip_prefix("CHECK ").filter(|_| kind == Kind::Nucleus).unwrap_or(&r[2]);
        let e = if kind == Kind::Mysql { unescaped(e) } else { e.into() };
        let e = e.trim_end().strip_suffix(" NOT VALID").filter(|_| kind == Kind::Nucleus).unwrap_or(&e);
        tables[t].checks.push(Check {
            was: Some(r[1].clone()),
            name: r[1].clone(),
            expression: bare(e),
            unchecked: r.get(3).is_some_and(|u| u == "y"),
        });
    }
    if kind == Kind::Mariadb {
        for r in texts(s, OWN_CHECKS)? {
            let Some(t) = at(&r[0]) else { continue };
            if let Some(c) = tables[t].columns.iter_mut().find(|c| c.name == r[1]) {
                c.check = bare(&r[2]);
            }
        }
    }
    for r in texts(s, q.foreign)? {
        let Some(t) = at(&r[0]) else { continue };
        let many = |v: &String| if kind == Kind::Nucleus { elements(v) } else { vec![v.clone()] };
        let (columns, to_columns) = (many(&r[2]), many(&r[5]));
        match tables[t].foreign_keys.last_mut() {
            Some(k) if k.name == r[1] => {
                k.columns.extend(columns);
                k.to_columns.extend(to_columns);
            }
            _ => tables[t].foreign_keys.push(Reference {
                was: Some(r[1].clone()),
                name: r[1].clone(),
                columns,
                to_schema: r[3].clone(),
                to: r[4].clone(),
                to_columns,
                on_delete: action(&r[6]),
                on_update: action(&r[7]),
                late: r.get(8).cloned().unwrap_or_default(),
                unchecked: r.get(9).is_some_and(|u| u == "y"),
            }),
        }
    }
    Ok(tables)
}

// ---------------------------------------------------------------- writing

struct Writer<'a> {
    kind: Kind,
    syntax: &'a Syntax,
    out: Script,
}

impl Writer<'_> {
    fn n(&self, name: &str) -> String {
        self.syntax.name(name)
    }

    fn text(&self, s: &str) -> String {
        let s = if self.syntax.backslash { s.replace('\\', "\\\\") } else { s.into() };
        format!("'{}'", s.replace('\'', "''"))
    }

    fn list(&self, names: &[String]) -> String {
        names
            .iter()
            .map(|c| if c.starts_with('(') { c.clone() } else { self.n(c) })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn put(&mut self, sql: String) {
        self.out.statements.push(sql);
    }

    fn warn(&mut self, w: impl Into<String>) {
        self.out.warnings.push(w.into());
    }

    fn alter(&mut self, table: &str, what: &str) {
        let t = self.n(table);
        self.put(format!("ALTER TABLE {t} {what}"));
    }

    fn column(&self, c: &Column) -> String {
        let (name, ty) = (self.n(&c.name), c.type_name.trim());
        let null = if c.nullable { "" } else { " NOT NULL" };
        let default = match c.default.trim() {
            "" => String::new(),
            d => format!(" DEFAULT {d}"),
        };
        let g = c.generated.trim();
        match self.kind {
            Kind::Nucleus | Kind::Postgres if !g.is_empty() => {
                format!("{name} {ty} GENERATED ALWAYS AS ({g}) STORED{null}")
            }
            Kind::Nucleus | Kind::Postgres => {
                let id = if c.identity { " GENERATED BY DEFAULT AS IDENTITY" } else { "" };
                format!("{name} {ty}{id}{null}{default}")
            }
            Kind::Mysql | Kind::Mariadb => {
                let comment = match &*c.comment {
                    "" => String::new(),
                    t => format!(" COMMENT {}", self.text(t)),
                };
                let extra = if c.extra.is_empty() { String::new() } else { format!(" {}", c.extra) };
                let check = match (self.kind, c.check.trim()) {
                    (Kind::Mariadb, e) if !e.is_empty() => {
                        // It says the column's name, which may be a new one.
                        let was = self.n(c.was.as_ref().unwrap_or(&c.name));
                        format!(" CHECK ({})", e.replace(&was, &name))
                    }
                    _ => String::new(),
                };
                if !g.is_empty() {
                    let (collate, stored) = match extra.rsplit_once(' ') {
                        Some((a, b)) => (a.to_string(), b.to_string()),
                        None => (String::new(), "STORED".into()),
                    };
                    let null = if self.kind == Kind::Mysql { null } else { "" };
                    return format!(
                        "{name} {ty}{collate} GENERATED ALWAYS AS ({g}) {stored}{null}{comment}{check}"
                    );
                }
                let null = if c.nullable { " NULL" } else { " NOT NULL" };
                let id = if c.identity { " AUTO_INCREMENT" } else { "" };
                format!("{name} {ty}{null}{default}{id}{extra}{comment}{check}")
            }
            Kind::Sqlserver if !g.is_empty() => format!("{name} AS ({g})"),
            Kind::Sqlserver => {
                let id = if c.identity { " IDENTITY" } else { "" };
                format!("{name} {ty}{id}{}{default}", if c.nullable { " NULL" } else { " NOT NULL" })
            }
            Kind::Oracle if !g.is_empty() => format!("{name} {ty} GENERATED ALWAYS AS ({g}){null}"),
            Kind::Oracle => {
                let id = if c.identity { " GENERATED BY DEFAULT AS IDENTITY" } else { "" };
                format!("{name} {ty}{default}{id}{null}")
            }
        }
    }

    fn named(&self, name: &str, what: &str) -> String {
        if name.trim().is_empty() { what.into() } else { format!("CONSTRAINT {} {what}", self.n(name)) }
    }

    fn reference(&self, k: &Reference) -> String {
        let mut s = format!(
            "FOREIGN KEY ({}) REFERENCES {} ({})",
            self.list(&k.columns),
            if k.to_schema.is_empty() { self.n(&k.to) } else { self.syntax.path(&k.to_schema, &k.to) },
            self.list(&k.to_columns)
        );
        for (on, a) in [("DELETE", &k.on_delete), ("UPDATE", &k.on_update)] {
            if !a.is_empty() && a != "no action" && !(on == "UPDATE" && self.kind == Kind::Oracle) {
                s += &format!(" ON {on} {}", a.to_ascii_uppercase());
            }
        }
        s += late(&k.late);
        self.named(&k.name, &s)
    }

    fn index(&mut self, table: &str, i: &Index) {
        if i.constraint {
            let what = self.named(&i.name, &format!("UNIQUE ({})", self.list(&i.columns)));
            return self.alter(table, &format!("ADD {what}"));
        }
        let name = if i.name.trim().is_empty() {
            let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect::<String>();
            let parts: Vec<String> = i.columns.iter().map(|c| plain(c)).collect();
            format!("{}_{}_idx", parted(table).1, parts.join("_")).chars().take(60).collect()
        } else {
            i.name.clone()
        };
        // Only Oracle would make it in another schema than its table's.
        let name = if self.kind == Kind::Oracle { beside(table, &name) } else { name };
        let method = match &*i.method {
            "" | "btree" => String::new(),
            m => format!(" USING {m}"),
        };
        let some = match i.condition.trim() {
            "" => String::new(),
            c => format!(" WHERE {c}"),
        };
        self.put(format!(
            "CREATE {}INDEX {} ON {}{method} ({}){some}",
            if i.unique { "UNIQUE " } else { "" },
            self.n(&name),
            self.n(table),
            self.list(&i.columns)
        ));
    }

    fn drop_index(&mut self, table: &str, i: &Index) {
        let n = self.n(i.was.as_ref().unwrap_or(&i.name));
        if i.constraint {
            self.alter(table, &format!("DROP CONSTRAINT {n}"));
        } else if self.kind.mysql() || self.kind == Kind::Sqlserver {
            let t = self.n(table);
            self.put(format!("DROP INDEX {n} ON {t}"));
        } else {
            let n = self.n(&beside(table, i.was.as_ref().unwrap_or(&i.name)));
            self.put(format!("DROP INDEX {n}"));
        }
    }

    /// The rows from before it are looked at now.
    fn validate(&mut self, table: &str, name: &str) {
        let n = self.n(name);
        self.alter(table, &format!("VALIDATE CONSTRAINT {n}"));
        self.warn(format!("{name}: a row that does not meet it stops this."));
    }

    fn drop_reference(&mut self, table: &str, name: &str) {
        let what = if self.kind.mysql() { "DROP FOREIGN KEY" } else { "DROP CONSTRAINT" };
        let n = self.n(name);
        self.alter(table, &format!("{what} {n}"));
    }

    fn comment(&mut self, on: &str, path: &str, text: &str) {
        let empty = if self.kind == Kind::Oracle { "''" } else { "NULL" };
        let t = if text.is_empty() { empty.into() } else { self.text(text) };
        self.put(format!("COMMENT ON {on} {path} IS {t}"));
    }

    /// SQL Server's way to rename.
    fn sp_rename(&mut self, path: &str, to: &str, what: &str) {
        let what = if what.is_empty() { String::new() } else { format!(", N'{what}'") };
        self.put(format!("EXEC sp_rename N{}, N{}{what}", self.text(path), self.text(to)));
    }

    fn rename_table(&mut self, was: &str, to: &str) {
        if self.kind == Kind::Sqlserver {
            let path = self.syntax.quoted(was);
            self.sp_rename(&path, to, "");
        } else {
            let n = self.n(to);
            self.alter(was, &format!("RENAME TO {n}"));
        }
    }

    fn rename_column(&mut self, table: &str, from: &str, to: &str) {
        if self.kind == Kind::Sqlserver {
            let path = format!("{}.{}", self.syntax.quoted(table), self.syntax.quoted(from));
            self.sp_rename(&path, to, "COLUMN");
        } else {
            let (a, b) = (self.n(from), self.n(to));
            self.alter(table, &format!("RENAME COLUMN {a} TO {b}"));
        }
    }

    fn create(&mut self, t: &TableDesign) {
        let mut parts: Vec<String> = t.columns.iter().map(|c| self.column(c)).collect();
        if !t.key.is_empty() {
            parts.push(self.named(&t.key_name, &format!("PRIMARY KEY ({})", self.list(&t.key))));
        }
        for i in t.indexes.iter().filter(|i| i.constraint) {
            parts.push(self.named(&i.name, &format!("UNIQUE ({})", self.list(&i.columns))));
        }
        for c in t.checks.iter().filter(|c| !c.unchecked) {
            parts.push(self.named(&c.name, &format!("CHECK ({})", c.expression.trim())));
        }
        for k in t.foreign_keys.iter().filter(|k| !k.unchecked) {
            parts.push(self.reference(k));
        }
        let name = self.n(&t.name);
        let comment = if self.kind.mysql() && !t.comment.is_empty() {
            format!(" COMMENT = {}", self.text(&t.comment))
        } else {
            String::new()
        };
        self.put(format!("CREATE TABLE {name} (\n  {}\n){comment}", parts.join(",\n  ")));
        for i in t.indexes.iter().filter(|i| !i.constraint) {
            self.index(&t.name, i);
        }
        // Within the table it would count as looked at.
        for c in t.checks.iter().filter(|c| c.unchecked) {
            let what = self.named(&c.name, &format!("CHECK ({})", c.expression.trim()));
            self.alter(&t.name, &format!("ADD {what} NOT VALID"));
        }
        for k in t.foreign_keys.iter().filter(|k| k.unchecked) {
            let what = self.reference(k);
            self.alter(&t.name, &format!("ADD {what} NOT VALID"));
        }
        if !self.kind.mysql() && self.kind != Kind::Sqlserver {
            if !t.comment.is_empty() {
                self.comment("TABLE", &name, &t.comment);
            }
            for c in t.columns.iter().filter(|c| !c.comment.is_empty()) {
                let path = format!("{name}.{}", self.n(&c.name));
                self.comment("COLUMN", &path, &c.comment);
            }
        }
    }

    /// One column into another; it has its new name already.
    fn change(&mut self, table: &str, a: &Column, b: &Column) -> Result<(), String> {
        if a.generated != b.generated {
            return Err(format!(
                "how {} is computed cannot be changed: drop the column and add it anew",
                b.name
            ));
        }
        let (n, ty) = (self.n(&b.name), b.type_name.trim().to_string());
        let (retyped, default) = (a.type_name != b.type_name, b.default.trim().to_string());
        if retyped {
            self.warn(format!(
                "{}: {} becomes {ty}: values that do not fit stop the change.",
                b.name, a.type_name
            ));
        }
        if a.nullable && !b.nullable {
            self.warn(format!("{} will take no NULL: rows that have one stop the change.", b.name));
        }
        let sets = retyped || a.nullable != b.nullable || a.default != b.default;
        match self.kind {
            Kind::Nucleus | Kind::Postgres => {
                if a.identity != b.identity {
                    let what =
                        if b.identity { "ADD GENERATED BY DEFAULT AS IDENTITY" } else { "DROP IDENTITY" };
                    self.alter(table, &format!("ALTER COLUMN {n} {what}"));
                }
                // The old default may not fit the new type.
                if !a.default.is_empty() && (retyped || default.is_empty()) {
                    self.alter(table, &format!("ALTER COLUMN {n} DROP DEFAULT"));
                }
                if retyped {
                    self.alter(table, &format!("ALTER COLUMN {n} TYPE {ty} USING {n}::{ty}"));
                }
                if !default.is_empty() && (retyped || a.default != b.default) {
                    self.alter(table, &format!("ALTER COLUMN {n} SET DEFAULT {default}"));
                }
                if a.nullable != b.nullable {
                    let what = if b.nullable { "DROP" } else { "SET" };
                    self.alter(table, &format!("ALTER COLUMN {n} {what} NOT NULL"));
                }
            }
            Kind::Mysql | Kind::Mariadb => {
                if sets || a.identity != b.identity || a.comment != b.comment {
                    let c = self.column(b);
                    self.alter(table, &format!("MODIFY COLUMN {c}"));
                }
            }
            Kind::Sqlserver => {
                if a.identity != b.identity {
                    return Err(format!("{}: SQL Server sets numbering only when a column is made", b.name));
                }
                // A default is a constraint, and its name is in `extra`.
                let anew = a.default != b.default || (retyped && !a.default.is_empty());
                if anew && !a.default.is_empty() {
                    let d = self.n(&a.extra);
                    self.alter(table, &format!("DROP CONSTRAINT {d}"));
                }
                if retyped || a.nullable != b.nullable {
                    let null = if b.nullable { "NULL" } else { "NOT NULL" };
                    self.alter(table, &format!("ALTER COLUMN {n} {ty} {null}"));
                }
                if anew && !default.is_empty() {
                    self.alter(table, &format!("ADD DEFAULT {default} FOR {n}"));
                }
            }
            Kind::Oracle => {
                if a.identity && !b.identity {
                    self.alter(table, &format!("MODIFY ({n} DROP IDENTITY)"));
                } else if b.identity && !a.identity {
                    return Err(format!("{}: Oracle sets numbering only when a column is made", b.name));
                }
                if sets {
                    let mut what = n.clone();
                    if retyped {
                        what += &format!(" {ty}");
                    }
                    if a.default != b.default {
                        what += &format!(" DEFAULT {}", if default.is_empty() { "NULL" } else { &default });
                    }
                    if a.nullable != b.nullable {
                        what += if b.nullable { " NULL" } else { " NOT NULL" };
                    }
                    self.alter(table, &format!("MODIFY ({what})"));
                }
            }
        }
        if a.comment != b.comment && !self.kind.mysql() && self.kind != Kind::Sqlserver {
            let path = format!("{}.{n}", self.n(table));
            self.comment("COLUMN", &path, &b.comment);
        }
        Ok(())
    }

    fn alterations(&mut self, before: &TableDesign, after: &TableDesign) -> Result<(), String> {
        let old = |name: &Option<String>| before.columns.iter().find(|c| c.was == *name && name.is_some());
        let renames: Vec<(String, String)> = after
            .columns
            .iter()
            .filter_map(|c| c.was.clone().filter(|w| *w != c.name).map(|w| (w, c.name.clone())))
            .collect();
        let dropped: Vec<&Column> =
            before.columns.iter().filter(|b| !after.columns.iter().any(|a| a.was == b.was)).collect();
        // What was there, by the columns' new names: to compare with.
        let now = |names: &[String]| -> Vec<String> {
            names.iter().map(|n| renames.iter().find(|r| r.0 == *n).map_or(n, |r| &r.1).clone()).collect()
        };
        let indexes: Vec<Index> =
            before.indexes.iter().map(|i| Index { columns: now(&i.columns), ..i.clone() }).collect();
        let foreign: Vec<Reference> = before
            .foreign_keys
            .iter()
            .map(|k| Reference {
                columns: now(&k.columns),
                to: if k.to == before.name && k.to_schema.is_empty() {
                    after.name.clone()
                } else {
                    k.to.clone()
                },
                to_columns: if k.to == before.name && k.to_schema.is_empty() {
                    now(&k.to_columns)
                } else {
                    k.to_columns.clone()
                },
                ..k.clone()
            })
            .collect();
        let was = before.name.as_str();

        // Away with what stands on the columns.
        let same = |a: &Reference, b: &Reference| {
            let plain = |s: &str| if s.is_empty() { "no action".to_string() } else { s.to_string() };
            (&a.name, &a.columns, &a.to_schema, &a.to, &a.to_columns)
                == (&b.name, &b.columns, &b.to_schema, &b.to, &b.to_columns)
                && plain(&a.on_delete) == plain(&b.on_delete)
                && plain(&a.on_update) == plain(&b.on_update)
                // What was looked at once cannot be taken for not.
                && (!a.unchecked || b.unchecked)
        };
        let kept_foreign = |k: &Reference| after.foreign_keys.iter().any(|a| a.was == k.was && same(a, k));
        // An index under another name only is renamed, not built again.
        let body = |i: &Index| {
            (i.columns.clone(), i.unique, i.method.clone(), i.constraint, i.condition.trim().to_string())
        };
        let kept_index = |i: &Index| after.indexes.iter().find(|a| a.was == i.was && body(a) == body(i));
        // MySQL gives up no index a relation stands on: the relation steps
        // aside and comes back with one of its own.
        let aside = |k: &Reference| {
            self.kind.mysql()
                && indexes.iter().any(|i| i.columns.starts_with(&k.columns) && kept_index(i).is_none())
        };
        let aside: Vec<Option<String>> = foreign.iter().filter(|k| aside(k)).map(|k| k.was.clone()).collect();
        for k in foreign.iter().filter(|k| !kept_foreign(k) || aside.contains(&k.was)) {
            self.drop_reference(was, &k.name);
        }
        let same_check = |a: &Check, b: &Check| {
            (&a.name, &a.expression) == (&b.name, &b.expression) && (!a.unchecked || b.unchecked)
        };
        let kept_check = |k: &Check| after.checks.iter().any(|a| a.was == k.was && same_check(a, k));
        for k in before.checks.iter().filter(|k| !kept_check(k)) {
            let n = self.n(&k.name);
            self.alter(was, &format!("DROP CONSTRAINT {n}"));
        }
        for i in &indexes {
            if kept_index(i).is_none() {
                if i.special && after.indexes.iter().any(|a| a.was == i.was) {
                    return Err(format!(
                        "{} has more to it than is shown here: drop it, and add another",
                        i.name
                    ));
                }
                self.drop_index(was, i);
            }
        }
        let rekeyed = now(&before.key) != after.key;
        if rekeyed && self.kind == Kind::Nucleus {
            return Err("nucleus keeps a table's primary key as it was made: \
                        make a new table with the other key, and copy the rows"
                .into());
        }
        if rekeyed && !before.key.is_empty() {
            if self.kind.mysql() {
                // Together with the new one: a numbered column is never without.
                let add = if after.key.is_empty() {
                    String::new()
                } else {
                    let new: Vec<String> = after
                        .key
                        .iter()
                        .map(|n| renames.iter().find(|r| r.1 == *n).map_or(n, |r| &r.0).clone())
                        .collect();
                    format!(", ADD PRIMARY KEY ({})", self.list(&new))
                };
                self.alter(was, &format!("DROP PRIMARY KEY{add}"));
            } else {
                let n = self.n(&before.key_name);
                self.alter(was, &format!("DROP CONSTRAINT {n}"));
            }
            self.warn("The primary key changes: what refers to it may stop this.");
        }

        // Names, then columns.
        let t = after.name.as_str();
        if t != was {
            let ((from, old), (to, new)) = (parted(was), parted(t));
            // Its new name first: the old one may be taken where it goes.
            if self.kind.mysql() {
                let n = self.n(t);
                self.alter(was, &format!("RENAME TO {n}"));
            } else if old != new {
                self.rename_table(was, new);
            }
            if from != to {
                let (s, now) = (self.n(to), beside(was, new));
                match self.kind {
                    Kind::Postgres | Kind::Nucleus => self.alter(&now, &format!("SET SCHEMA {s}")),
                    Kind::Sqlserver => {
                        let n = self.n(&now);
                        self.put(format!("ALTER SCHEMA {s} TRANSFER {n}"));
                    }
                    Kind::Mysql | Kind::Mariadb => {}
                    _ => return Err(format!("{old} cannot be moved to another schema in this database")),
                }
            }
            self.warn(format!("Programs and queries that name {was} will not find it."));
        }
        for c in &dropped {
            if self.kind == Kind::Sqlserver && !c.default.is_empty() {
                let d = self.n(&c.extra);
                self.alter(t, &format!("DROP CONSTRAINT {d}"));
            }
            let n = self.n(&c.name);
            self.alter(t, &format!("DROP COLUMN {n}"));
            self.warn(format!("{} is dropped with everything in it.", c.name));
        }
        let mut names: Vec<String> =
            before.columns.iter().filter(|c| !dropped.contains(c)).map(|c| c.name.clone()).collect();
        let mut left = renames.clone();
        while !left.is_empty() {
            // One whose new name is free; in a circle one steps aside.
            let i = left.iter().position(|r| !names.contains(&r.1));
            let (from, to) = match i {
                Some(i) => left.remove(i),
                None => {
                    let aside = format!("{}_renamed", left[0].0);
                    let from = std::mem::replace(&mut left[0].0, aside.clone());
                    (from, aside)
                }
            };
            self.rename_column(t, &from, &to);
            names.retain(|n| *n != from);
            names.push(to);
        }
        for c in &after.columns {
            match old(&c.was) {
                Some(o) => self.change(t, o, c)?,
                None => {
                    if !c.nullable && c.default.trim().is_empty() && c.generated.is_empty() && !c.identity {
                        self.warn(format!(
                            "{} takes no NULL and has no default: a table with rows refuses it.",
                            c.name
                        ));
                    }
                    let d = self.column(c);
                    let add = match self.kind {
                        Kind::Sqlserver => format!("ADD {d}"),
                        Kind::Oracle => format!("ADD ({d})"),
                        _ => format!("ADD COLUMN {d}"),
                    };
                    self.alter(t, &add);
                    if !c.comment.is_empty() && !self.kind.mysql() && self.kind != Kind::Sqlserver {
                        let path = format!("{}.{}", self.n(t), self.n(&c.name));
                        self.comment("COLUMN", &path, &c.comment);
                    }
                }
            }
        }

        // And what stands on them again.
        if rekeyed && !after.key.is_empty() && !(self.kind.mysql() && !before.key.is_empty()) {
            let key = self.named(&after.key_name, &format!("PRIMARY KEY ({})", self.list(&after.key)));
            self.alter(t, &format!("ADD {key}"));
        }
        for i in &after.indexes {
            match indexes.iter().find(|o| i.was.is_some() && o.was == i.was && body(o) == body(i)) {
                Some(o) if o.name != i.name => {
                    let (a, b) = (self.n(&o.name), self.n(&i.name));
                    match self.kind {
                        Kind::Mysql | Kind::Mariadb => self.alter(t, &format!("RENAME INDEX {a} TO {b}")),
                        Kind::Sqlserver => {
                            let path = format!("{}.{}", self.syntax.quoted(t), self.syntax.quoted(&o.name));
                            self.sp_rename(&path, &i.name, "INDEX");
                        }
                        _ if i.constraint => self.alter(t, &format!("RENAME CONSTRAINT {a} TO {b}")),
                        _ => {
                            let a = self.n(&beside(t, &o.name));
                            self.put(format!("ALTER INDEX {a} RENAME TO {b}"));
                        }
                    }
                }
                Some(_) => {}
                None => {
                    if i.unique {
                        self.warn(format!("{}: rows that are alike stop this.", self.list(&i.columns)));
                    }
                    self.index(t, i);
                }
            }
        }
        for c in &after.checks {
            if let Some(o) = before.checks.iter().find(|o| o.was == c.was && same_check(c, o)) {
                if o.unchecked && !c.unchecked {
                    self.validate(t, &c.name);
                }
                continue;
            }
            let what = self.named(&c.name, &format!("CHECK ({})", c.expression.trim()));
            self.alter(t, &format!("ADD {what}{}", if c.unchecked { " NOT VALID" } else { "" }));
        }
        for k in &after.foreign_keys {
            let old =
                foreign.iter().find(|o| o.was == k.was && same(k, o)).filter(|_| !aside.contains(&k.was));
            let Some(o) = old else {
                let what = self.reference(k);
                self.alter(t, &format!("ADD {what}{}", if k.unchecked { " NOT VALID" } else { "" }));
                continue;
            };
            if o.late != k.late {
                let n = self.n(&k.name);
                let how = if k.late.is_empty() { " NOT DEFERRABLE" } else { late(&k.late) };
                self.alter(t, &format!("ALTER CONSTRAINT {n}{how}"));
            }
            if o.unchecked && !k.unchecked {
                self.validate(t, &k.name);
            }
        }
        if before.comment != after.comment {
            if self.kind.mysql() {
                let c = self.text(&after.comment);
                self.alter(t, &format!("COMMENT = {c}"));
            } else if self.kind != Kind::Sqlserver {
                let n = self.n(t);
                self.comment("TABLE", &n, &after.comment);
            }
        }
        Ok(())
    }
}

/// `name`, in the schema `table` is in.
fn beside(table: &str, name: &str) -> String {
    match table.split_once(JOINT) {
        Some((schema, _)) => format!("{schema}{JOINT}{name}"),
        None => name.into(),
    }
}

/// What is not a table yet: the first thing missing.
fn complete(t: &TableDesign) -> Result<(), String> {
    let has = |n: &String| n.starts_with('(') || t.columns.iter().any(|c| c.name == *n);
    let called = |what: &str, name: &str| {
        if name.trim().is_empty() { format!("a new {what}") } else { format!("the {what} {name}") }
    };
    if parted(&t.name).1.trim().is_empty() {
        return Err("the table needs a name".into());
    }
    if t.columns.is_empty() {
        return Err("the table needs a column".into());
    }
    for (i, c) in t.columns.iter().enumerate() {
        if c.name.trim().is_empty() {
            return Err(format!("column {} needs a name", i + 1));
        }
        if c.type_name.trim().is_empty() {
            return Err(format!("{} needs a type", c.name));
        }
        if t.columns[..i].iter().any(|o| o.name == c.name) {
            return Err(format!("two columns are called {}", c.name));
        }
    }
    let gone = |what: &str, names: &[String]| match names.iter().find(|n| !has(n)) {
        Some(n) => Err(format!("{what} uses {n}, which is no column of the table")),
        None if names.is_empty() => Err(format!("{what} needs a column")),
        None => Ok(()),
    };
    if !t.key.is_empty() {
        gone("the primary key", &t.key)?;
    }
    for i in &t.indexes {
        gone(&called("index", &i.name), &i.columns)?;
    }
    for c in &t.checks {
        if c.expression.trim().is_empty() {
            return Err(format!("{} needs a condition", called("check", &c.name)));
        }
    }
    for k in &t.foreign_keys {
        let what = called("relation", &k.name);
        gone(&what, &k.columns)?;
        if k.to.is_empty() {
            return Err(format!("{what} needs a table to refer to"));
        }
        if k.columns.len() != k.to_columns.len() || k.to_columns.iter().any(String::is_empty) {
            return Err(format!("{what} needs a column there for each one here"));
        }
    }
    Ok(())
}

/// New names as the database would take them without quotes, where that is
/// in capitals: else each use of them would need the quotes.
fn folded(t: &TableDesign, syntax: &Syntax) -> TableDesign {
    let mut t = t.clone();
    if syntax.plain != Plain::Upper {
        return t;
    }
    let fold = |was: &Option<String>, name: &mut String| {
        let (schema, own) = parted(name);
        let plain = own.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if plain && was.as_ref() != Some(name) {
            let at = if schema.is_empty() { 0 } else { schema.len() + JOINT.len_utf8() };
            name[at..].make_ascii_uppercase();
        }
    };
    let own = t.name.clone();
    fold(&t.was, &mut t.name);
    let mut now = std::collections::HashMap::new();
    for c in &mut t.columns {
        let old = c.name.clone();
        fold(&c.was, &mut c.name);
        now.insert(old, c.name.clone());
    }
    let follow = |names: &mut Vec<String>| {
        for n in names {
            if let Some(new) = now.get(n) {
                n.clone_from(new);
            }
        }
    };
    follow(&mut t.key);
    for i in &mut t.indexes {
        fold(&i.was, &mut i.name);
        follow(&mut i.columns);
    }
    for c in &mut t.checks {
        fold(&c.was, &mut c.name);
    }
    for k in &mut t.foreign_keys {
        fold(&k.was, &mut k.name);
        follow(&mut k.columns);
        if k.to == own && k.to_schema.is_empty() {
            k.to.clone_from(&t.name);
            follow(&mut k.to_columns);
        }
    }
    t
}

/// The statements that make `before` into `after`: a table that is new has
/// no before, one to be dropped no after. `all`: the schema's tables, for
/// those that refer to it.
pub fn script(
    kind: Kind,
    syntax: &Syntax,
    all: &[TableDesign],
    before: Option<&TableDesign>,
    after: Option<&TableDesign>,
) -> Result<Script, String> {
    let after = after.map(|t| folded(t, syntax));
    let after = after.as_ref();
    let mut w = Writer { kind, syntax, out: Script::default() };
    match (before, after) {
        (None, Some(t)) => {
            complete(t)?;
            w.create(t);
        }
        (Some(b), Some(a)) => {
            complete(a)?;
            w.alterations(b, a)?;
        }
        (Some(b), None) => {
            for t in all.iter().filter(|t| t.name != b.name) {
                for k in t.foreign_keys.iter().filter(|k| k.to == b.name && k.to_schema.is_empty()) {
                    w.drop_reference(&t.name, &k.name);
                    w.warn(format!("{} loses its foreign key {}.", t.name, k.name));
                }
            }
            let n = w.n(&b.name);
            w.put(format!("DROP TABLE {n}"));
            w.warn(format!("{} is dropped with all its rows.", b.name));
        }
        (None, None) => {}
    }
    Ok(w.out)
}

/// The statements that give a table, or a column of it, another name.
pub fn rename(kind: Kind, syntax: &Syntax, table: &str, column: &str, to: &str) -> Vec<String> {
    let mut w = Writer { kind, syntax, out: Script::default() };
    if column.is_empty() {
        w.rename_table(table, to)
    } else {
        w.rename_column(table, column, to)
    }
    w.out.statements
}

/// How far it got.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Outcome {
    /// Statements that are in effect.
    pub done: usize,
    pub of: usize,
    pub error: Option<Failure>,
    /// The one that failed.
    pub at: Option<String>,
}

/// Makes the changes, if `before` is still what is there. Where the
/// database can, all of them or none.
pub fn apply(
    s: &mut dyn Session,
    kind: Kind,
    before: Option<&TableDesign>,
    after: Option<&TableDesign>,
) -> Result<Outcome, Failure> {
    let all = read(s, kind)?;
    if let Some(b) = before
        && all.iter().find(|t| t.name == b.name) != Some(b)
    {
        return Err(Failure::new(format!("{} was changed meanwhile: open it again", b.name)));
    }
    let plan = script(kind, &s.caps().syntax, &all, before, after).map_err(Failure::new)?;
    Ok(run(s, kind, &plan.statements, true))
}

/// Runs the statements, `together` where the database can.
pub fn run(s: &mut dyn Session, kind: Kind, statements: &[String], together: bool) -> Outcome {
    let mut out = Outcome { of: statements.len(), ..Outcome::default() };
    let together = together && kind.rules().together && statements.len() > 1;
    // A table in use elsewhere is waited for a moment, not for ever.
    let wait = match kind {
        Kind::Nucleus | Kind::Postgres => "SET lock_timeout = '10s'",
        Kind::Mysql | Kind::Mariadb => "SET SESSION lock_wait_timeout = 10",
        Kind::Sqlserver => "SET LOCK_TIMEOUT 10000",
        Kind::Oracle => "ALTER SESSION SET ddl_lock_timeout = 10",
    };
    let _ = texts(s, wait);
    let begin = if kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" };
    if together && let Err(e) = texts(s, begin) {
        out.error = Some(e);
        return out;
    }
    for sql in statements {
        if let Err(e) = texts(s, sql) {
            (out.error, out.at) = (Some(e), Some(sql.clone()));
            break;
        }
        out.done += 1;
    }
    if together {
        if out.error.is_some() {
            let _ = texts(s, "ROLLBACK");
            out.done = 0;
        } else if let Err(e) = texts(s, "COMMIT") {
            (out.error, out.done) = (Some(e), 0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces() {
        assert_eq!(elements(r#"{a,"b,c","d\"e"}"#), ["a", "b,c", "d\"e"]);
        assert!(elements("{}").is_empty());
        assert_eq!(bare("((a > 0) AND (b > 0))"), "(a > 0) AND (b > 0)");
        assert_eq!(bare("(a) + (b)"), "(a) + (b)");
        assert_eq!(bare("(a <> ')')"), "a <> ')'");
    }

    fn table() -> TableDesign {
        let column = |n: &str, t: &str| Column {
            was: Some(n.into()),
            name: n.into(),
            type_name: t.into(),
            nullable: true,
            ..Column::default()
        };
        TableDesign {
            was: Some("t".into()),
            name: "t".into(),
            columns: vec![column("a", "integer"), column("b", "integer"), column("c", "text")],
            key: vec!["a".into()],
            key_name: "t_pkey".into(),
            indexes: vec![Index {
                was: Some("t_b".into()),
                name: "t_b".into(),
                columns: vec!["b".into()],
                method: "btree".into(),
                ..Index::default()
            }],
            ..TableDesign::default()
        }
    }

    fn made(kind: Kind, a: &TableDesign) -> Vec<String> {
        script(kind, &Syntax::default(), &[], Some(&table()), Some(a)).unwrap().statements
    }

    #[test]
    fn only_what_changed() {
        assert!(made(Kind::Postgres, &table()).is_empty());
        // Two columns change names with each other: what stands on them stays.
        let mut t = table();
        t.columns[0].name = "b".into();
        t.columns[1].name = "a".into();
        t.key = vec!["b".into()];
        t.indexes[0].columns = vec!["a".into()];
        assert_eq!(
            made(Kind::Nucleus, &t),
            [
                "ALTER TABLE t RENAME COLUMN a TO a_renamed",
                "ALTER TABLE t RENAME COLUMN b TO a",
                "ALTER TABLE t RENAME COLUMN a_renamed TO b",
            ]
        );
        let mut t = table();
        t.indexes[0].name = "other".into();
        assert_eq!(made(Kind::Postgres, &t), ["ALTER INDEX t_b RENAME TO other"]);
        t.key = vec!["b".into()];
        let why = script(Kind::Nucleus, &Syntax::default(), &[], Some(&table()), Some(&t)).unwrap_err();
        assert!(why.contains("primary key"), "{why}");
    }
}
