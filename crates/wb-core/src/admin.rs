// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A server looked after: who is connected and what they run, who waits for
//! whom, how loaded it is, its roles and what they may do. The questions are
//! each database's own, their answers have the same columns.

use serde::{Deserialize, Serialize};

use crate::design::Kind;
use crate::script;

/// A number of the server's, asked for again and again.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Measure {
    pub key: &'static str,
    pub label: &'static str,
    /// It only grows: how fast is what matters.
    pub grows: bool,
    /// `""`, `bytes`, `seconds`.
    pub unit: &'static str,
    /// Above zero it is worth a look.
    pub alarming: bool,
}

/// A question whose answer is shown as it comes.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct List {
    pub name: &'static str,
    pub about: &'static str,
    pub sql: &'static str,
}

/// What can be asked and done on a database's server.
#[derive(Clone, Debug, Serialize)]
pub struct Admin {
    pub kind: Kind,
    /// `name`, `value` for each of [`Admin::measures`].
    pub load: &'static str,
    pub measures: Vec<Measure>,
    /// See [`ACTIVITY`].
    pub activity: &'static str,
    /// It tells what each session runs.
    pub statements: bool,
    /// It tells which session waits for which.
    pub blocking: bool,
    /// Another session's statement can be stopped; the session ended.
    pub cancel: bool,
    pub end: bool,
    /// See [`ROLES`].
    pub roles: &'static str,
    pub role: RoleRules,
    /// See [`COSTS`]: what the statements cost, the dearest first.
    pub costs: List,
    pub lists: Vec<List>,
    /// What it does about deadlocks.
    pub deadlocks: &'static str,
}

/// Answered by a nucleus that tells what each session runs, and lets an
/// administrator stop it: since 0.4.8.
pub const TELLS: &str =
    "SELECT state, statement, transaction_started, nc_session_id() FROM nc_catalog.sessions LIMIT 0";

impl Admin {
    /// For a nucleus that answers [`TELLS`].
    pub fn telling(mut self) -> Self {
        self.activity = "SELECT CAST(id AS text) AS id, user_name, client_addr AS client, front_end AS app, branch AS database_name, state, extract(epoch FROM now() - coalesce(CASE WHEN state = 'active' THEN statement_started END, state_changed, started)) AS seconds, extract(epoch FROM now() - transaction_started) AS txn_seconds, CAST(NULL AS text) AS waits_for, CAST(NULL AS text) AS blocked_by, coalesce(id = nc_session_id(), false) AS own, statement FROM nc_catalog.sessions ORDER BY state = 'active' DESC, started";
        (self.statements, self.cancel, self.end) = (true, true, true);
        self
    }

    /// For a nucleus that has databases beside its main one: since 0.5.0.
    pub fn several(mut self) -> Self {
        self.roles = "SELECT r.name, r.login, r.superuser, r.createrole, r.createdb, r.connection_limit, CAST(r.valid_until AS text) AS valid_until, (SELECT string_agg(m.role, ', ' ORDER BY m.role) FROM nc_catalog.role_members m WHERE m.member = r.name) AS member_of, false AS built_in, r.login AS account, r.replication FROM nc_catalog.roles r ORDER BY r.name";
        (self.role.createdb, self.role.replication) = (true, true);
        self
    }

    /// Without what an engine that runs in this process does not have.
    pub fn local(mut self) -> Self {
        self.lists.retain(|l| !matches!(l.name, "Replication" | "Cluster"));
        self
    }
}

/// The columns of the sessions' list.
pub const ACTIVITY: [&str; 12] = [
    "id",
    "user_name",
    "client",
    "app",
    "database_name",
    "state",
    "seconds",
    "txn_seconds",
    "waits_for",
    "blocked_by",
    "own",
    "statement",
];

/// The columns of what the statements cost; what a server does not count is
/// NULL.
pub const COSTS: [&str; 10] = [
    "query",
    "user_name",
    "calls",
    "errors",
    "mean_ms",
    "max_ms",
    "total_ms",
    "rows_read",
    "rows_returned",
    "last_call",
];

/// The columns of the roles' list.
pub const ROLES: [&str; 11] = [
    "name",
    "login",
    "superuser",
    "createrole",
    "createdb",
    "connection_limit",
    "valid_until",
    "member_of",
    "built_in",
    // It is someone's account, not only a role, whether it may log in now or not.
    "account",
    // Replicas may log in with it.
    "replication",
];

/// The columns of what a role was granted.
pub const GRANTS: [&str; 4] = ["kind", "object", "privilege", "grantable"];

/// What can be set for a role.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct RoleRules {
    pub superuser: bool,
    pub createrole: bool,
    pub createdb: bool,
    pub replication: bool,
    pub limit: bool,
    pub valid_until: bool,
    /// A name is `user@host`.
    pub host: bool,
    /// Roles can be members of roles.
    pub members: bool,
    /// Without an administrator who can log in it is open to all, by its
    /// default login: the last one stays. Since 0.5.0 it sees to that itself.
    pub last_admin: bool,
    pub table_privileges: &'static [&'static str],
}

const fn m(key: &'static str, label: &'static str) -> Measure {
    Measure { key, label, grows: false, unit: "", alarming: false }
}
const fn grows(key: &'static str, label: &'static str) -> Measure {
    Measure { grows: true, ..m(key, label) }
}
const fn alarm(m: Measure) -> Measure {
    Measure { alarming: true, ..m }
}
const fn unit(m: Measure, unit: &'static str) -> Measure {
    Measure { unit, ..m }
}

const NUCLEUS_COSTS: List = List {
    name: "Statements",
    about: "Since the server was started, constants left out.",
    sql: "SELECT query, user_name, calls, errors, mean_ms, max_ms, total_ms, rows_read, rows_returned, CAST(last_call AS text) AS last_call FROM nc_catalog.statements ORDER BY nc_catalog.statements.total_ms DESC LIMIT 1000",
};
const POSTGRES_COSTS: List = List {
    name: "Statements",
    about: "Since the statistics began, constants left out. The server has to have the extension pg_stat_statements.",
    sql: "SELECT query, pg_get_userbyid(userid)::text AS user_name, calls, NULL::bigint AS errors, mean_exec_time AS mean_ms, max_exec_time AS max_ms, total_exec_time AS total_ms, NULL::bigint AS rows_read, rows AS rows_returned, NULL::text AS last_call FROM pg_stat_statements WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) ORDER BY total_exec_time DESC LIMIT 1000",
};
const MYSQL_COSTS: List = List {
    name: "Statements",
    about: "Since the server was started, constants left out. The server has to run with performance_schema.",
    sql: "SELECT DIGEST_TEXT AS query, CAST(NULL AS CHAR) AS user_name, COUNT_STAR AS calls, SUM_ERRORS AS errors, AVG_TIMER_WAIT / 1e9 AS mean_ms, MAX_TIMER_WAIT / 1e9 AS max_ms, SUM_TIMER_WAIT / 1e9 AS total_ms, SUM_ROWS_EXAMINED AS rows_read, SUM_ROWS_SENT AS rows_returned, CAST(LAST_SEEN AS CHAR) AS last_call FROM performance_schema.events_statements_summary_by_digest WHERE DIGEST_TEXT IS NOT NULL ORDER BY SUM_TIMER_WAIT DESC LIMIT 1000",
};
const SQLSERVER_COSTS: List = List {
    name: "Statements",
    about: "Of the statements whose plans the server still keeps.",
    sql: "SELECT TOP 1000 SUBSTRING(t.text, q.statement_start_offset / 2 + 1, (CASE WHEN q.statement_end_offset = -1 THEN DATALENGTH(t.text) ELSE q.statement_end_offset END - q.statement_start_offset) / 2 + 1) AS query, CAST(NULL AS varchar(1)) AS user_name, q.execution_count AS calls, CAST(NULL AS bigint) AS errors, q.total_elapsed_time / 1000.0 / q.execution_count AS mean_ms, q.max_elapsed_time / 1000.0 AS max_ms, q.total_elapsed_time / 1000.0 AS total_ms, CAST(NULL AS bigint) AS rows_read, q.total_rows AS rows_returned, CONVERT(varchar(30), q.last_execution_time, 120) AS last_call FROM sys.dm_exec_query_stats q CROSS APPLY sys.dm_exec_sql_text(q.sql_handle) t ORDER BY q.total_elapsed_time DESC",
};
const ORACLE_COSTS: List = List {
    name: "Statements",
    about: "Of the statements still in the shared pool, the server's own left out.",
    sql: "SELECT sql_text AS query, parsing_schema_name AS user_name, executions AS calls, CAST(NULL AS NUMBER) AS errors, elapsed_time / 1000 / GREATEST(executions, 1) AS mean_ms, CAST(NULL AS NUMBER) AS max_ms, elapsed_time / 1000 AS total_ms, CAST(NULL AS NUMBER) AS rows_read, rows_processed AS rows_returned, TO_CHAR(last_active_time, 'YYYY-MM-DD HH24:MI:SS') AS last_call FROM v$sqlarea WHERE parsing_schema_name <> 'SYS' ORDER BY elapsed_time DESC FETCH FIRST 1000 ROWS ONLY",
};

const NUCLEUS_LISTS: &[List] = &[
    List {
        name: "Indexes it would like",
        about: "Statements read many rows for want of these.",
        sql: "SELECT table_name, create_statement, calls, rows_read, rows_read_with_index, example_query FROM nc_catalog.index_advice",
    },
    List {
        name: "Settings",
        about: "Of the database.",
        sql: "SELECT name, value, \"default\", is_set, description FROM nc_catalog.database_settings ORDER BY name",
    },
    List {
        name: "Audit log",
        about: "Logins, definitions changed, rights given: the newest first.",
        sql: "SELECT at, kind, ok, code, user_name, client_addr, front_end, detail FROM nc_catalog.audit ORDER BY seq DESC LIMIT 1000",
    },
    List {
        name: "Who may connect",
        about: "The rules by which logins are let in, in their order.",
        sql: "SELECT * FROM nc_catalog.access_rules ORDER BY position",
    },
    List {
        name: "Row security",
        about: "Which rows of a table a role may see and write.",
        sql: "SELECT * FROM nc_catalog.policies ORDER BY table_name, name",
    },
    List {
        name: "Tokens",
        about: "Logins for programs and AI models, with their limits.",
        sql: "SELECT * FROM nc_catalog.tokens ORDER BY name",
    },
    List { name: "Branches", about: "Copies of the database.", sql: "SELECT * FROM nc_catalog.branches" },
    List {
        name: "Replication",
        about: "Those that follow this server, or whom it follows, and how far behind.",
        sql: "SELECT * FROM nc_catalog.replication",
    },
    List {
        name: "Cluster",
        about: "The nodes, empty for a single server.",
        sql: "SELECT * FROM nc_catalog.nodes",
    },
    List {
        name: "History kept",
        about: "How far back tables can be seen as they were.",
        sql: "SELECT * FROM nc_catalog.history",
    },
];

const POSTGRES_LISTS: &[List] = &[
    List {
        name: "Tables",
        about: "Their size, and how they are read; many dead rows want a VACUUM.",
        sql: "SELECT schemaname AS schema, relname AS \"table\", n_live_tup AS rows, n_dead_tup AS dead_rows, pg_size_pretty(pg_total_relation_size(relid)) AS size, pg_size_pretty(pg_indexes_size(relid)) AS indexes, seq_scan AS whole_reads, idx_scan AS index_reads, n_tup_ins AS inserted, n_tup_upd AS updated, n_tup_del AS deleted, last_autovacuum, last_autoanalyze FROM pg_stat_user_tables ORDER BY pg_total_relation_size(relid) DESC LIMIT 1000",
    },
    List {
        name: "Indexes not used",
        about: "Since the statistics began. Keys are left out; a replica may use one that is not used here.",
        sql: "SELECT s.schemaname AS schema, s.relname AS \"table\", s.indexrelname AS index, pg_size_pretty(pg_relation_size(s.indexrelid)) AS size FROM pg_stat_user_indexes s JOIN pg_index i ON i.indexrelid = s.indexrelid WHERE s.idx_scan = 0 AND NOT i.indisunique ORDER BY pg_relation_size(s.indexrelid) DESC LIMIT 1000",
    },
    List {
        name: "Locks",
        about: "Those on tables and transactions, the ones waited for first.",
        sql: "SELECT l.pid, a.usename AS \"user\", l.locktype AS kind, l.relation::regclass::text AS \"table\", l.mode, l.granted, left(a.query, 300) AS statement FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid WHERE l.pid <> pg_backend_pid() AND l.locktype IN ('relation', 'tuple', 'transactionid', 'advisory') ORDER BY l.granted, l.pid LIMIT 2000",
    },
    List {
        name: "Counts by database",
        about: "Their sizes, and deadlocks since the statistics began.",
        sql: "SELECT d.datname AS database, pg_get_userbyid(d.datdba) AS owner, CASE WHEN has_database_privilege(d.datname, 'CONNECT') THEN pg_size_pretty(pg_database_size(d.datname)) END AS size, s.numbackends AS sessions, s.deadlocks, s.conflicts, s.stats_reset FROM pg_database d JOIN pg_stat_database s ON s.datid = d.oid WHERE NOT d.datistemplate ORDER BY d.datname",
    },
    List {
        name: "Replication",
        about: "Those that follow this server.",
        sql: "SELECT application_name AS name, client_addr::text AS address, state, sync_state, write_lag, flush_lag, replay_lag FROM pg_stat_replication",
    },
    List {
        name: "Settings",
        about: "Those changed first.",
        sql: "SELECT name, setting AS value, unit, boot_val AS \"default\", source, pending_restart, short_desc AS description FROM pg_settings ORDER BY source = 'default', name",
    },
];

const MYSQL_TABLES: List = List {
    name: "Tables",
    about: "Their size; the number of rows is the server's estimate.",
    sql: "SELECT TABLE_SCHEMA AS `schema`, TABLE_NAME AS `table`, ENGINE AS engine, TABLE_ROWS AS row_count, ROUND(DATA_LENGTH / 1048576, 1) AS data_mb, ROUND(INDEX_LENGTH / 1048576, 1) AS index_mb, UPDATE_TIME AS changed FROM information_schema.TABLES WHERE TABLE_TYPE = 'BASE TABLE' AND TABLE_SCHEMA NOT IN ('mysql', 'sys', 'performance_schema', 'information_schema') ORDER BY DATA_LENGTH + INDEX_LENGTH DESC LIMIT 1000",
};
const MYSQL_INNODB: List = List {
    name: "Last deadlock",
    about: "InnoDB's report: under LATEST DETECTED DEADLOCK it tells who held what. Double-click it to read it whole.",
    sql: "SHOW ENGINE INNODB STATUS",
};
const MYSQL_SETTINGS: List = List { name: "Settings", about: "Of the server.", sql: "SHOW GLOBAL VARIABLES" };

const MYSQL_LISTS: &[List] = &[
    MYSQL_TABLES,
    List {
        name: "Locks",
        about: "Rows waited for, and who has them.",
        sql: "SELECT waiting_pid, waiting_query, blocking_pid, blocking_query, locked_table, locked_index, wait_age_secs FROM sys.innodb_lock_waits",
    },
    MYSQL_INNODB,
    MYSQL_SETTINGS,
];

const MARIADB_LISTS: &[List] = &[
    MYSQL_TABLES,
    List {
        name: "Locks",
        about: "Transactions waited for, and by whom.",
        sql: "SELECT w.trx_mysql_thread_id AS waiting_pid, w.trx_query AS waiting_query, b.trx_mysql_thread_id AS blocking_pid, b.trx_query AS blocking_query, b.trx_started AS blocking_since FROM information_schema.INNODB_LOCK_WAITS l JOIN information_schema.INNODB_TRX w ON w.trx_id = l.requesting_trx_id JOIN information_schema.INNODB_TRX b ON b.trx_id = l.blocking_trx_id",
    },
    MYSQL_INNODB,
    MYSQL_SETTINGS,
];

const SQLSERVER_LISTS: &[List] = &[
    List {
        name: "Tables",
        about: "Of this database, with their size.",
        sql: "SELECT s.name AS [schema], t.name AS [table], SUM(CASE WHEN p.index_id IN (0, 1) THEN p.row_count END) AS [rows], CAST(SUM(p.reserved_page_count) / 128.0 AS decimal(18, 1)) AS size_mb FROM sys.dm_db_partition_stats p JOIN sys.tables t ON t.object_id = p.object_id JOIN sys.schemas s ON s.schema_id = t.schema_id GROUP BY s.name, t.name ORDER BY SUM(p.reserved_page_count) DESC",
    },
    List {
        name: "Last deadlocks",
        about: "The server's own record of them, as XML: double-click one to read it whole.",
        sql: "SELECT TOP 50 x.e.value('@timestamp', 'datetime2') AS at, CAST(x.e.query('.') AS nvarchar(max)) AS report FROM (SELECT CAST(t.target_data AS xml) AS d FROM sys.dm_xe_session_targets t JOIN sys.dm_xe_sessions s ON s.address = t.event_session_address WHERE s.name = 'system_health' AND t.target_name = 'ring_buffer') r CROSS APPLY r.d.nodes('RingBufferTarget/event[@name=\"xml_deadlock_report\"]') AS x(e) ORDER BY 1 DESC",
    },
    List {
        name: "Settings",
        about: "Of the server.",
        sql: "SELECT name, CAST(value AS nvarchar(200)) AS value, CAST(value_in_use AS nvarchar(200)) AS in_use, description FROM sys.configurations ORDER BY name",
    },
];

const ORACLE_LISTS: &[List] = &[
    List {
        name: "Tablespaces",
        about: "The room they take.",
        sql: "SELECT tablespace_name, ROUND(SUM(bytes) / 1048576, 1) AS size_mb FROM dba_data_files GROUP BY tablespace_name ORDER BY 2 DESC",
    },
    List {
        name: "Settings",
        about: "Those changed first.",
        sql: "SELECT name, value, isdefault AS is_default, description FROM v$parameter ORDER BY isdefault, name",
    },
];

const HOLDS: &str = "The server finds a deadlock by itself and gives up one of the transactions, which fails and can be run again. \
                     What only waits is not a deadlock: it goes on when the one it waits for ends.";

impl Kind {
    pub fn admin(self) -> Admin {
        let privileges: &[&str] = match self {
            Self::Nucleus => &["SELECT", "INSERT", "UPDATE", "DELETE", "REFERENCES"],
            Self::Postgres => &["SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER"],
            Self::Mysql | Self::Mariadb => &[
                "SELECT",
                "INSERT",
                "UPDATE",
                "DELETE",
                "CREATE",
                "ALTER",
                "DROP",
                "INDEX",
                "REFERENCES",
                "TRIGGER",
            ],
            Self::Sqlserver => &["SELECT", "INSERT", "UPDATE", "DELETE", "REFERENCES", "ALTER", "CONTROL"],
            Self::Oracle => &["SELECT", "INSERT", "UPDATE", "DELETE", "REFERENCES", "ALTER", "INDEX"],
        };
        let role = RoleRules {
            superuser: matches!(self, Self::Nucleus | Self::Postgres),
            createrole: matches!(self, Self::Nucleus | Self::Postgres),
            createdb: self == Self::Postgres,
            replication: self == Self::Postgres,
            limit: matches!(self, Self::Nucleus | Self::Postgres | Self::Mysql | Self::Mariadb),
            valid_until: matches!(self, Self::Nucleus | Self::Postgres),
            host: matches!(self, Self::Mysql | Self::Mariadb),
            members: true,
            last_admin: self == Self::Nucleus,
            table_privileges: privileges,
        };
        match self {
            Self::Nucleus => Admin {
                kind: self,
                load: "SELECT name, CAST(sum(value) AS double precision) AS value FROM nc_catalog.metrics WHERE kind <> 'histogram' GROUP BY name",
                measures: vec![
                    m("nucleus_sessions", "Sessions"),
                    m("nucleus_transactions_running", "Transactions running"),
                    grows("nucleus_statements_total", "Statements"),
                    grows("nucleus_commits_total", "Commits"),
                    alarm(grows("nucleus_conflicts_total", "Conflicts (40001)")),
                    alarm(grows("nucleus_statement_errors_total", "Statements failed")),
                    grows("nucleus_rows_read_total", "Rows read"),
                    unit(grows("nucleus_wal_bytes_total", "Written to the log"), "bytes"),
                    unit(m("nucleus_oldest_transaction_seconds", "Longest transaction"), "seconds"),
                    unit(m("nucleus_data_file_bytes", "Data file"), "bytes"),
                    grows("nucleus_cache_hits_total", "Cache hits"),
                    grows("nucleus_cache_misses_total", "Cache misses"),
                    alarm(grows("nucleus_logins_locked_total", "Logins locked out")),
                ],
                activity: "SELECT CAST(id AS text) AS id, user_name, client_addr AS client, front_end AS app, CAST(NULL AS text) AS database_name, CAST(NULL AS text) AS state, extract(epoch FROM now() - started) AS seconds, CAST(NULL AS double precision) AS txn_seconds, CAST(NULL AS text) AS waits_for, CAST(NULL AS text) AS blocked_by, false AS own, CAST(NULL AS text) AS statement FROM nc_catalog.sessions ORDER BY started",
                statements: false,
                blocking: false,
                cancel: false,
                end: false,
                roles: "SELECT r.name, r.login, r.superuser, r.createrole, false AS createdb, r.connection_limit, CAST(r.valid_until AS text) AS valid_until, (SELECT string_agg(m.role, ', ' ORDER BY m.role) FROM nc_catalog.role_members m WHERE m.member = r.name) AS member_of, false AS built_in, r.login AS account, false AS replication FROM nc_catalog.roles r ORDER BY r.name",
                role,
                costs: NUCLEUS_COSTS,
                lists: NUCLEUS_LISTS.to_vec(),
                deadlocks: "nucleus has no deadlocks: a transaction never waits for another's lock. Of two that write the same row one fails with 40001 and can be run again; how often that happens is under Conflicts.",
            },
            Self::Postgres => Admin {
                kind: self,
                load: "SELECT v.name, v.value::double precision AS value FROM (SELECT sum(xact_commit) AS commits, sum(xact_rollback) AS rollbacks, sum(deadlocks) AS deadlocks, sum(blks_hit) AS hits, sum(blks_read) AS reads, sum(tup_returned) AS rows_read, sum(tup_inserted + tup_updated + tup_deleted) AS rows_written, sum(temp_bytes) AS temp FROM pg_stat_database) d, (SELECT count(*) AS sessions, count(*) FILTER (WHERE state = 'active') AS active, count(*) FILTER (WHERE wait_event_type = 'Lock') AS waiting, coalesce(max(extract(epoch FROM now() - xact_start)), 0) AS longest FROM pg_stat_activity WHERE backend_type = 'client backend') a, LATERAL (VALUES ('sessions', a.sessions::numeric), ('active', a.active), ('waiting', a.waiting), ('longest', a.longest::numeric), ('commits', d.commits), ('rollbacks', d.rollbacks), ('deadlocks', d.deadlocks), ('hits', d.hits), ('reads', d.reads), ('rows_read', d.rows_read), ('rows_written', d.rows_written), ('temp', d.temp), ('size', pg_database_size(current_database()))) AS v(name, value)",
                measures: vec![
                    m("sessions", "Sessions"),
                    m("active", "At work"),
                    alarm(m("waiting", "Waiting for a lock")),
                    alarm(grows("deadlocks", "Deadlocks")),
                    grows("commits", "Commits"),
                    grows("rollbacks", "Rollbacks"),
                    grows("rows_read", "Rows read"),
                    grows("rows_written", "Rows written"),
                    unit(m("longest", "Longest transaction"), "seconds"),
                    unit(m("size", "This database"), "bytes"),
                    grows("hits", "Cache hits"),
                    grows("reads", "Cache misses"),
                    unit(grows("temp", "Temporary files"), "bytes"),
                ],
                activity: "SELECT pid::text AS id, usename::text AS user_name, coalesce(client_addr::text, 'local') AS client, application_name AS app, datname::text AS database_name, state, extract(epoch FROM now() - CASE WHEN state = 'active' THEN query_start ELSE state_change END)::double precision AS seconds, extract(epoch FROM now() - xact_start)::double precision AS txn_seconds, CASE WHEN state = 'active' THEN wait_event_type || ': ' || wait_event END AS waits_for, nullif(array_to_string(pg_blocking_pids(pid), ', '), '') AS blocked_by, pid = pg_backend_pid() AS own, query AS statement FROM pg_stat_activity WHERE backend_type = 'client backend' ORDER BY state = 'active' DESC NULLS LAST, xact_start NULLS LAST, pid",
                statements: true,
                blocking: true,
                cancel: true,
                end: true,
                roles: "SELECT r.rolname::text AS name, r.rolcanlogin AS login, r.rolsuper AS superuser, r.rolcreaterole AS createrole, r.rolcreatedb AS createdb, nullif(r.rolconnlimit, -1) AS connection_limit, r.rolvaliduntil::text AS valid_until, (SELECT string_agg(g.rolname, ', ' ORDER BY g.rolname) FROM pg_auth_members m JOIN pg_roles g ON g.oid = m.roleid WHERE m.member = r.oid) AS member_of, r.rolname LIKE 'pg\\_%' AS built_in, r.rolcanlogin AS account, r.rolreplication AS replication FROM pg_roles r ORDER BY 9, 1",
                role,
                costs: POSTGRES_COSTS,
                lists: POSTGRES_LISTS.to_vec(),
                deadlocks: HOLDS,
            },
            Self::Mysql | Self::Mariadb => {
                let maria = self == Self::Mariadb;
                Admin {
                    kind: self,
                    load: if maria {
                        "SELECT LOWER(VARIABLE_NAME) AS name, CAST(VARIABLE_VALUE AS DOUBLE) AS value FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME IN ('Threads_connected', 'Threads_running', 'Questions', 'Com_commit', 'Com_rollback', 'Innodb_row_lock_current_waits', 'Innodb_deadlocks', 'Rows_read', 'Slow_queries', 'Bytes_sent', 'Innodb_buffer_pool_read_requests', 'Innodb_buffer_pool_reads', 'Innodb_buffer_pool_bytes_data')"
                    } else {
                        "SELECT LOWER(VARIABLE_NAME) AS name, CAST(VARIABLE_VALUE AS DOUBLE) AS value FROM performance_schema.global_status WHERE VARIABLE_NAME IN ('Threads_connected', 'Threads_running', 'Questions', 'Innodb_row_lock_current_waits', 'Innodb_rows_read', 'Slow_queries', 'Bytes_sent', 'Innodb_buffer_pool_read_requests', 'Innodb_buffer_pool_reads', 'Innodb_buffer_pool_bytes_data') UNION ALL SELECT REPLACE(EVENT_NAME, 'statement/sql/', 'com_'), CAST(COUNT_STAR AS DOUBLE) FROM performance_schema.events_statements_summary_global_by_event_name WHERE EVENT_NAME IN ('statement/sql/commit', 'statement/sql/rollback') UNION ALL SELECT 'innodb_deadlocks', CAST(COUNT AS DOUBLE) FROM information_schema.INNODB_METRICS WHERE NAME = 'lock_deadlocks'"
                    },
                    measures: vec![
                        m("threads_connected", "Sessions"),
                        m("threads_running", "At work"),
                        alarm(m("innodb_row_lock_current_waits", "Waiting for a lock")),
                        alarm(grows("innodb_deadlocks", "Deadlocks")),
                        grows("questions", "Statements"),
                        grows("com_commit", "Commits"),
                        grows("com_rollback", "Rollbacks"),
                        alarm(grows("slow_queries", "Slow statements")),
                        grows(if maria { "rows_read" } else { "innodb_rows_read" }, "Rows read"),
                        unit(grows("bytes_sent", "Sent"), "bytes"),
                        unit(m("innodb_buffer_pool_bytes_data", "Cache"), "bytes"),
                        grows("innodb_buffer_pool_read_requests", "Cache reads"),
                        grows("innodb_buffer_pool_reads", "Cache misses"),
                    ],
                    activity: if maria {
                        "SELECT CAST(p.ID AS CHAR) AS id, p.USER AS user_name, p.HOST AS client, '' AS app, p.DB AS database_name, p.COMMAND AS state, CAST(p.TIME AS DOUBLE) AS seconds, CAST(TIMESTAMPDIFF(SECOND, t.trx_started, NOW()) AS DOUBLE) AS txn_seconds, p.STATE AS waits_for, (SELECT GROUP_CONCAT(b.trx_mysql_thread_id SEPARATOR ', ') FROM information_schema.INNODB_LOCK_WAITS w JOIN information_schema.INNODB_TRX b ON b.trx_id = w.blocking_trx_id WHERE w.requesting_trx_id = t.trx_id) AS blocked_by, p.ID = CONNECTION_ID() AS own, p.INFO AS statement FROM information_schema.PROCESSLIST p LEFT JOIN information_schema.INNODB_TRX t ON t.trx_mysql_thread_id = p.ID WHERE p.COMMAND <> 'Daemon' ORDER BY p.COMMAND = 'Sleep', p.TIME DESC"
                    } else {
                        "SELECT CAST(p.ID AS CHAR) AS id, p.USER AS user_name, p.HOST AS client, '' AS app, p.DB AS database_name, p.COMMAND AS state, CAST(p.TIME AS DOUBLE) AS seconds, CAST(TIMESTAMPDIFF(SECOND, t.trx_started, NOW()) AS DOUBLE) AS txn_seconds, p.STATE AS waits_for, (SELECT GROUP_CONCAT(DISTINCT b.PROCESSLIST_ID SEPARATOR ', ') FROM performance_schema.data_lock_waits w JOIN performance_schema.threads r ON r.THREAD_ID = w.REQUESTING_THREAD_ID JOIN performance_schema.threads b ON b.THREAD_ID = w.BLOCKING_THREAD_ID WHERE r.PROCESSLIST_ID = p.ID) AS blocked_by, p.ID = CONNECTION_ID() AS own, p.INFO AS statement FROM performance_schema.processlist p LEFT JOIN information_schema.INNODB_TRX t ON t.trx_mysql_thread_id = p.ID WHERE p.COMMAND <> 'Daemon' ORDER BY p.COMMAND = 'Sleep', p.TIME DESC"
                    },
                    statements: true,
                    blocking: true,
                    cancel: true,
                    end: true,
                    roles: if maria {
                        "SELECT CASE WHEN u.is_role = 'Y' THEN u.User ELSE CONCAT(u.User, '@', u.Host) END AS name, (u.is_role = 'N' AND NOT EXISTS (SELECT 1 FROM mysql.global_priv g WHERE g.User = u.User AND g.Host = u.Host AND JSON_VALUE(g.Priv, '$.account_locked') IN ('1', 'true'))) AS login, u.Super_priv = 'Y' AS superuser, u.Create_user_priv = 'Y' AS createrole, u.Create_priv = 'Y' AS createdb, NULLIF(u.max_user_connections, 0) AS connection_limit, CAST(NULL AS CHAR) AS valid_until, (SELECT GROUP_CONCAT(m.Role SEPARATOR ', ') FROM mysql.roles_mapping m WHERE m.User = u.User AND m.Host = u.Host) AS member_of, u.User IN ('mariadb.sys', 'PUBLIC') AS built_in, u.is_role = 'N' AS account, 1 = 0 AS replication FROM mysql.user u ORDER BY built_in, name"
                    } else {
                        "SELECT CONCAT(u.User, '@', u.Host) AS name, u.account_locked = 'N' AS login, u.Super_priv = 'Y' AS superuser, u.Create_user_priv = 'Y' AS createrole, u.Create_priv = 'Y' AS createdb, NULLIF(u.max_user_connections, 0) AS connection_limit, CAST(NULL AS CHAR) AS valid_until, (SELECT GROUP_CONCAT(CONCAT(e.FROM_USER, '@', e.FROM_HOST) SEPARATOR ', ') FROM mysql.role_edges e WHERE e.TO_USER = u.User AND e.TO_HOST = u.Host) AS member_of, u.User IN ('mysql.sys', 'mysql.session', 'mysql.infoschema') AS built_in, 1 = 1 AS account, 1 = 0 AS replication FROM mysql.user u ORDER BY built_in, name"
                    },
                    role,
                    costs: MYSQL_COSTS,
                    lists: if maria { MARIADB_LISTS } else { MYSQL_LISTS }.to_vec(),
                    deadlocks: HOLDS,
                }
            }
            Self::Sqlserver => Admin {
                kind: self,
                load: "SELECT v.name, CAST(v.value AS float) AS value FROM (SELECT 'sessions' AS name, COUNT_BIG(*) AS value FROM sys.dm_exec_sessions WHERE is_user_process = 1 UNION ALL SELECT 'active', COUNT_BIG(*) FROM sys.dm_exec_requests r JOIN sys.dm_exec_sessions s ON s.session_id = r.session_id WHERE s.is_user_process = 1 UNION ALL SELECT 'waiting', COUNT_BIG(*) FROM sys.dm_exec_requests WHERE blocking_session_id <> 0 UNION ALL SELECT 'size', SUM(CAST(size AS bigint)) * 8192 FROM sys.database_files UNION ALL SELECT CASE RTRIM(counter_name) WHEN 'Batch Requests/sec' THEN 'statements' WHEN 'Number of Deadlocks/sec' THEN 'deadlocks' WHEN 'Transactions/sec' THEN 'transactions' ELSE 'memory' END, CASE RTRIM(counter_name) WHEN 'Total Server Memory (KB)' THEN cntr_value * 1024 ELSE cntr_value END FROM sys.dm_os_performance_counters WHERE RTRIM(counter_name) IN ('Batch Requests/sec', 'Total Server Memory (KB)') OR (RTRIM(counter_name) IN ('Number of Deadlocks/sec', 'Transactions/sec') AND RTRIM(instance_name) = '_Total')) v",
                measures: vec![
                    m("sessions", "Sessions"),
                    m("active", "At work"),
                    alarm(m("waiting", "Waiting for a lock")),
                    alarm(grows("deadlocks", "Deadlocks")),
                    grows("statements", "Batches"),
                    grows("transactions", "Transactions"),
                    unit(m("memory", "Memory"), "bytes"),
                    unit(m("size", "This database"), "bytes"),
                ],
                activity: "SELECT CAST(s.session_id AS varchar(12)) AS id, s.login_name AS user_name, s.host_name AS client, s.program_name AS app, DB_NAME(s.database_id) AS database_name, COALESCE(r.status, s.status) AS state, CAST(DATEDIFF(second, COALESCE(r.start_time, s.last_request_end_time, s.login_time), SYSDATETIME()) AS float) AS seconds, CAST((SELECT MAX(DATEDIFF(second, a.transaction_begin_time, SYSDATETIME())) FROM sys.dm_tran_session_transactions t JOIN sys.dm_tran_active_transactions a ON a.transaction_id = t.transaction_id WHERE t.session_id = s.session_id) AS float) AS txn_seconds, r.wait_type AS waits_for, CAST(NULLIF(r.blocking_session_id, 0) AS varchar(12)) AS blocked_by, CAST(CASE WHEN s.session_id = @@SPID THEN 1 ELSE 0 END AS bit) AS own, q.text AS statement FROM sys.dm_exec_sessions s LEFT JOIN sys.dm_exec_requests r ON r.session_id = s.session_id LEFT JOIN sys.dm_exec_connections c ON c.session_id = s.session_id AND c.parent_connection_id IS NULL OUTER APPLY sys.dm_exec_sql_text(COALESCE(r.sql_handle, c.most_recent_sql_handle)) q WHERE s.is_user_process = 1 ORDER BY CASE WHEN r.session_id IS NULL THEN 1 ELSE 0 END, s.session_id",
                statements: true,
                blocking: true,
                cancel: false,
                end: true,
                roles: "SELECT p.name, CAST(CASE WHEN p.type = 'R' THEN 0 WHEN l.is_disabled = 1 THEN 0 ELSE 1 END AS bit) AS login, CAST(COALESCE(IS_SRVROLEMEMBER('sysadmin', l.name), 0) AS bit) AS superuser, CAST(0 AS bit) AS createrole, CAST(0 AS bit) AS createdb, CAST(NULL AS int) AS connection_limit, CAST(NULL AS varchar(40)) AS valid_until, (SELECT STRING_AGG(CAST(g.name AS nvarchar(max)), ', ') FROM sys.database_role_members m JOIN sys.database_principals g ON g.principal_id = m.role_principal_id WHERE m.member_principal_id = p.principal_id) AS member_of, CAST(CASE WHEN p.is_fixed_role = 1 OR p.principal_id < 5 THEN 1 ELSE 0 END AS bit) AS built_in, CAST(CASE WHEN p.type = 'R' THEN 0 ELSE 1 END AS bit) AS account, CAST(0 AS bit) AS [replication] FROM sys.database_principals p LEFT JOIN sys.server_principals l ON l.sid = p.sid WHERE p.type IN ('S', 'U', 'G', 'R', 'E', 'X') ORDER BY built_in, p.name",
                role,
                costs: SQLSERVER_COSTS,
                lists: SQLSERVER_LISTS.to_vec(),
                deadlocks: HOLDS,
            },
            Self::Oracle => Admin {
                kind: self,
                load: "SELECT name, value FROM v$sysstat WHERE name IN ('logons current', 'user commits', 'user rollbacks', 'execute count', 'enqueue deadlocks', 'session logical reads', 'physical reads') UNION ALL SELECT 'active', COUNT(*) FROM v$session WHERE type = 'USER' AND status = 'ACTIVE' UNION ALL SELECT 'waiting', COUNT(*) FROM v$session WHERE blocking_session IS NOT NULL",
                measures: vec![
                    m("logons current", "Sessions"),
                    m("active", "At work"),
                    alarm(m("waiting", "Waiting for a lock")),
                    alarm(grows("enqueue deadlocks", "Deadlocks")),
                    grows("execute count", "Statements"),
                    grows("user commits", "Commits"),
                    grows("user rollbacks", "Rollbacks"),
                    grows("session logical reads", "Cache reads"),
                    grows("physical reads", "Cache misses"),
                ],
                activity: "SELECT s.sid || ',' || s.serial# AS id, s.username AS user_name, s.machine AS client, s.program AS app, s.schemaname AS database_name, s.status AS state, s.last_call_et AS seconds, (SELECT MAX(ROUND((SYSDATE - t.start_date) * 86400)) FROM v$transaction t WHERE t.addr = s.taddr) AS txn_seconds, CASE WHEN s.state = 'WAITING' THEN s.event END AS waits_for, (SELECT MAX(b.sid || ',' || b.serial#) FROM v$session b WHERE b.sid = s.blocking_session) AS blocked_by, CASE WHEN s.sid = SYS_CONTEXT('USERENV', 'SID') THEN 1 ELSE 0 END AS own, (SELECT MAX(q.sql_text) FROM v$sql q WHERE q.sql_id = COALESCE(s.sql_id, s.prev_sql_id)) AS statement FROM v$session s WHERE s.type = 'USER' ORDER BY s.status, s.last_call_et DESC",
                statements: true,
                blocking: true,
                cancel: true,
                end: true,
                roles: "SELECT u.username AS name, CASE WHEN u.account_status LIKE '%LOCKED%' THEN 0 ELSE 1 END AS login, (SELECT COUNT(*) FROM dba_role_privs p WHERE p.grantee = u.username AND p.granted_role = 'DBA') AS superuser, 0 AS createrole, 0 AS createdb, CAST(NULL AS NUMBER) AS connection_limit, TO_CHAR(u.expiry_date, 'YYYY-MM-DD') AS valid_until, (SELECT LISTAGG(p.granted_role, ', ') WITHIN GROUP (ORDER BY p.granted_role) FROM dba_role_privs p WHERE p.grantee = u.username) AS member_of, CASE WHEN u.oracle_maintained = 'Y' THEN 1 ELSE 0 END AS built_in, 1 AS account, 0 AS replication FROM dba_users u UNION ALL SELECT r.role, 0, 0, 0, 0, NULL, NULL, NULL, CASE WHEN r.oracle_maintained = 'Y' THEN 1 ELSE 0 END, 0, 0 FROM dba_roles r ORDER BY 9, 1",
                role,
                costs: ORACLE_COSTS,
                lists: ORACLE_LISTS.to_vec(),
                deadlocks: HOLDS,
            },
        }
    }

    /// A session's number as the list gave it: nothing else gets into a
    /// statement.
    fn session(self, id: &str) -> Result<&str, String> {
        let good = |s: &str| !s.is_empty() && s.len() < 20 && s.bytes().all(|b| b.is_ascii_digit());
        let fine = match self {
            Self::Oracle => id.split_once(',').is_some_and(|(a, b)| good(a) && good(b)),
            _ => good(id),
        };
        if fine { Ok(id) } else { Err(format!("“{id}” is not a session's number")) }
    }

    /// Stops what a session runs; the session goes on.
    pub fn cancel(self, id: &str) -> Result<String, String> {
        let id = self.session(id)?;
        match self {
            Self::Nucleus => Ok(format!("SELECT nc_cancel_statement({id})")),
            Self::Postgres => Ok(format!("SELECT pg_cancel_backend({id})")),
            Self::Mysql | Self::Mariadb => Ok(format!("KILL QUERY {id}")),
            Self::Oracle => Ok(format!("ALTER SYSTEM CANCEL SQL '{id}'")),
            Self::Sqlserver => Err("SQL Server can only end another session, not stop its statement".into()),
        }
    }

    /// Ends a session, its transaction undone.
    pub fn end(self, id: &str) -> Result<String, String> {
        let id = self.session(id)?;
        match self {
            Self::Postgres => Ok(format!("SELECT pg_terminate_backend({id})")),
            Self::Mysql | Self::Mariadb => Ok(format!("KILL {id}")),
            Self::Sqlserver => Ok(format!("KILL {id}")),
            Self::Oracle => Ok(format!("ALTER SYSTEM KILL SESSION '{id}' IMMEDIATE")),
            Self::Nucleus => Ok(format!("SELECT nc_end_session({id})")),
        }
    }

    /// What was granted to a role, itself.
    pub fn grants(self, role: &str) -> String {
        let r = lit(self, role);
        match self {
            Self::Nucleus => format!(
                "SELECT kind, CASE WHEN \"column\" IS NULL OR \"column\" = '' THEN object ELSE object || ' (' || \"column\" || ')' END AS object, privilege, grantable FROM nc_catalog.grants WHERE grantee = {r} ORDER BY 1, 2, 3"
            ),
            Self::Postgres => format!(
                "SELECT k.kind, k.object, a.privilege_type AS privilege, a.is_grantable AS grantable FROM pg_roles r, (SELECT CASE relkind WHEN 'S' THEN 'sequence' WHEN 'v' THEN 'view' WHEN 'm' THEN 'view' ELSE 'table' END AS kind, c.oid::regclass::text AS object, c.relacl AS acl FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') UNION ALL SELECT 'schema', quote_ident(nspname), nspacl FROM pg_namespace UNION ALL SELECT 'database', quote_ident(datname), datacl FROM pg_database UNION ALL SELECT 'function', oid::regprocedure::text, proacl FROM pg_proc WHERE pronamespace <> 'pg_catalog'::regnamespace) k, LATERAL aclexplode(k.acl) a WHERE r.rolname = {r} AND a.grantee = r.oid ORDER BY 1, 2, 3"
            ),
            Self::Mysql | Self::Mariadb => {
                // A role's host is empty where roles have none.
                let a = self.account(role);
                let g = format!("({}, {})", lit(self, &a), lit(self, &format!("{a}@''")));
                format!(
                    "SELECT 'server' AS kind, '*.*' AS object, PRIVILEGE_TYPE AS privilege, IS_GRANTABLE = 'YES' AS grantable FROM information_schema.USER_PRIVILEGES WHERE GRANTEE IN {g} UNION ALL SELECT 'schema', TABLE_SCHEMA, PRIVILEGE_TYPE, IS_GRANTABLE = 'YES' FROM information_schema.SCHEMA_PRIVILEGES WHERE GRANTEE IN {g} UNION ALL SELECT 'table', CONCAT(TABLE_SCHEMA, '.', TABLE_NAME), PRIVILEGE_TYPE, IS_GRANTABLE = 'YES' FROM information_schema.TABLE_PRIVILEGES WHERE GRANTEE IN {g} ORDER BY 1, 2, 3"
                )
            }
            Self::Sqlserver => format!(
                "SELECT LOWER(d.class_desc) AS kind, COALESCE(CASE d.class WHEN 1 THEN OBJECT_SCHEMA_NAME(d.major_id) + '.' + OBJECT_NAME(d.major_id) WHEN 3 THEN SCHEMA_NAME(d.major_id) END, DB_NAME()) AS object, CASE WHEN d.state = 'D' THEN 'DENY ' ELSE '' END + d.permission_name AS privilege, CAST(CASE WHEN d.state = 'W' THEN 1 ELSE 0 END AS bit) AS grantable FROM sys.database_permissions d JOIN sys.database_principals p ON p.principal_id = d.grantee_principal_id WHERE p.name = {r} ORDER BY 1, 2, 3"
            ),
            Self::Oracle => format!(
                "SELECT 'table' AS kind, owner || '.' || table_name AS object, privilege, CASE WHEN grantable = 'YES' THEN 1 ELSE 0 END AS grantable FROM dba_tab_privs WHERE grantee = {r} UNION ALL SELECT 'system', NULL, privilege, CASE WHEN admin_option = 'YES' THEN 1 ELSE 0 END FROM dba_sys_privs WHERE grantee = {r} ORDER BY 1, 2, 3"
            ),
        }
    }

    /// A role as a statement names it.
    fn account(self, name: &str) -> String {
        match self {
            // The host is after the last @; a role has none.
            Self::Mysql | Self::Mariadb => match name.rsplit_once('@') {
                Some((u, h)) => format!("{}@{}", lit(self, u), lit(self, h)),
                None => lit(self, name),
            },
            _ => self.syntax().quoted(name),
        }
    }
}

fn lit(kind: Kind, s: &str) -> String {
    let mut o = String::new();
    script::text(&mut o, kind, s);
    o
}

/// A role made, changed, or gone; rights given or taken.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Change {
    Create {
        name: String,
        #[serde(flatten)]
        set: RoleSet,
    },
    Alter {
        name: String,
        #[serde(flatten)]
        set: RoleSet,
    },
    Drop {
        name: String,
        /// Someone's account (else only a role).
        #[serde(default)]
        account: bool,
    },
    Join {
        role: String,
        member: String,
    },
    Leave {
        role: String,
        member: String,
    },
    Grant {
        name: String,
        privileges: Vec<String>,
        schema: String,
        /// Empty: all tables of the schema.
        table: String,
        #[serde(default)]
        grantable: bool,
    },
    Revoke {
        name: String,
        privileges: Vec<String>,
        schema: String,
        table: String,
    },
}

/// What is set; what is `None` stays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RoleSet {
    pub password: Option<String>,
    pub login: Option<bool>,
    pub superuser: Option<bool>,
    pub createrole: Option<bool>,
    pub createdb: Option<bool>,
    pub replication: Option<bool>,
    /// Negative: none.
    pub limit: Option<i64>,
    /// Empty: for ever.
    pub valid_until: Option<String>,
}

/// A statement, and as it may be shown: without the password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    pub sql: String,
    pub shown: String,
}

/// In place of a password in what is shown.
const HIDDEN: &str = "'•••'";

/// The statements that make a change.
pub fn statements(kind: Kind, change: &Change) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    let named = |n: &str| {
        let n = n.trim();
        if n.is_empty() || n.contains('\0') { Err("it needs a name") } else { Ok(kind.account(n)) }
    };
    let plain = |s: String| Step { shown: s.clone(), sql: s };
    match change {
        Change::Create { name, set } | Change::Alter { name, set } => {
            let new = matches!(change, Change::Create { .. });
            let n = named(name)?;
            let login = set.login.unwrap_or(false);
            if new && login && set.password.is_none() && kind != Kind::Nucleus && kind != Kind::Postgres {
                return Err("it needs a password to log in".into());
            }
            if kind == Kind::Oracle && set.password.as_ref().is_some_and(|p| p.contains('"')) {
                return Err("a password cannot have a \" in it there".into());
            }
            let secret = |p: &str| match kind {
                Kind::Oracle => format!("\"{p}\""),
                _ => lit(kind, p),
            };
            // Once as it is run, once as it is shown.
            let mut both = [Vec::new(), Vec::new()];
            for (i, out) in both.iter_mut().enumerate() {
                let hide = |p: &str| if i == 0 { secret(p) } else { HIDDEN.into() };
                roles(kind, &n, new, set, &hide, out)?;
            }
            let [run, shown] = both;
            out.extend(run.into_iter().zip(shown).map(|(sql, shown)| Step { sql, shown }));
            if out.is_empty() {
                return Err("nothing is changed".into());
            }
        }
        Change::Drop { name, account } => {
            let n = named(name)?;
            match kind {
                Kind::Nucleus | Kind::Postgres => out.push(plain(format!("DROP ROLE {n}"))),
                Kind::Mysql | Kind::Mariadb if *account || name.contains('@') => {
                    out.push(plain(format!("DROP USER {n}")))
                }
                Kind::Sqlserver if *account => {
                    out.push(plain(format!("DROP USER {n}")));
                    out.push(plain(format!("DROP LOGIN {n}")));
                }
                Kind::Oracle if *account => out.push(plain(format!("DROP USER {n}"))),
                _ => out.push(plain(format!("DROP ROLE {n}"))),
            }
        }
        Change::Join { role, member } => {
            let (r, m) = (named(role)?, named(member)?);
            out.push(plain(match kind {
                Kind::Sqlserver => format!("ALTER ROLE {r} ADD MEMBER {m}"),
                _ => format!("GRANT {r} TO {m}"),
            }));
            if kind == Kind::Mysql {
                // Else it has the role, but not in use.
                out.push(plain(format!("SET DEFAULT ROLE ALL TO {m}")));
            }
        }
        Change::Leave { role, member } => {
            let (r, m) = (named(role)?, named(member)?);
            out.push(plain(match kind {
                Kind::Sqlserver => format!("ALTER ROLE {r} DROP MEMBER {m}"),
                _ => format!("REVOKE {r} FROM {m}"),
            }));
        }
        Change::Grant { name, privileges, schema, table, .. }
        | Change::Revoke { name, privileges, schema, table } => {
            let n = named(name)?;
            let known = kind.admin().role.table_privileges;
            if privileges.is_empty() {
                return Err("no right is chosen".into());
            }
            if let Some(p) = privileges.iter().find(|p| !known.contains(&p.as_str())) {
                return Err(format!("“{p}” is not a right there"));
            }
            let s = kind.syntax();
            let on = match (table.is_empty(), kind) {
                (false, _) => format!(
                    "{}{}",
                    if kind == Kind::Sqlserver { "OBJECT::" } else { "" },
                    s.path(schema, table)
                ),
                (true, Kind::Nucleus) if schema.is_empty() => "ALL TABLES IN SCHEMA public".into(),
                (true, _) if schema.is_empty() => {
                    return Err("choose a table, or a schema for all its tables".into());
                }
                (true, Kind::Nucleus | Kind::Postgres) => format!("ALL TABLES IN SCHEMA {}", s.name(schema)),
                (true, Kind::Mysql | Kind::Mariadb) => format!("{}.*", s.name(schema)),
                (true, Kind::Sqlserver) => format!("SCHEMA::{}", s.name(schema)),
                (true, Kind::Oracle) => return Err("Oracle gives rights on one table at a time".into()),
            };
            let p = privileges.join(", ");
            match change {
                Change::Grant { grantable, .. } => {
                    // Without the schema's a table's right is of no use.
                    if matches!(kind, Kind::Nucleus | Kind::Postgres) && !schema.is_empty() {
                        out.push(plain(format!("GRANT USAGE ON SCHEMA {} TO {n}", s.name(schema))));
                    }
                    let more = if *grantable { " WITH GRANT OPTION" } else { "" };
                    out.push(plain(format!("GRANT {p} ON {on} TO {n}{more}")));
                }
                _ => out.push(plain(format!("REVOKE {p} ON {on} FROM {n}"))),
            }
        }
    }
    Ok(out)
}

fn roles(
    kind: Kind,
    n: &str,
    new: bool,
    set: &RoleSet,
    secret: &dyn Fn(&str) -> String,
    out: &mut Vec<String>,
) -> Result<(), String> {
    let verb = if new { "CREATE" } else { "ALTER" };
    match kind {
        Kind::Nucleus | Kind::Postgres => {
            let mut o = Vec::new();
            for (on, word) in [
                (set.login, "LOGIN"),
                (set.superuser, "SUPERUSER"),
                (set.createrole, "CREATEROLE"),
                (set.createdb, "CREATEDB"),
                (set.replication, "REPLICATION"),
            ] {
                match on {
                    Some(true) => o.push(word.to_string()),
                    Some(false) if !new => o.push(format!("NO{word}")),
                    _ => {}
                }
            }
            match set.limit {
                Some(l) if l >= 0 || !new => o.push(format!("CONNECTION LIMIT {}", l.max(-1))),
                _ => {}
            }
            if let Some(p) = &set.password {
                o.push(format!("PASSWORD {}", secret(p)));
            }
            match set.valid_until.as_deref().map(str::trim) {
                Some("") if !new => o.push("VALID UNTIL 'infinity'".into()),
                Some(v) if !v.is_empty() => o.push(format!("VALID UNTIL {}", lit(kind, v))),
                _ => {}
            }
            if new || !o.is_empty() {
                let with = if o.is_empty() { String::new() } else { format!(" WITH {}", o.join(" ")) };
                out.push(format!("{verb} ROLE {n}{with}"));
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            if new && set.login != Some(true) {
                out.push(format!("CREATE ROLE {n}"));
                return Ok(());
            }
            let mut o = String::new();
            if let Some(p) = &set.password {
                o += &format!(" IDENTIFIED BY {}", secret(p));
            }
            if let Some(l) = set.limit.filter(|l| *l >= 0 || !new) {
                o += &format!(" WITH MAX_USER_CONNECTIONS {}", l.max(0));
            }
            match set.login {
                Some(true) if !new => o += " ACCOUNT UNLOCK",
                Some(false) => o += " ACCOUNT LOCK",
                _ => {}
            }
            if new || !o.is_empty() {
                out.push(format!("{verb} USER {n}{o}"));
            }
        }
        Kind::Sqlserver => {
            if new && set.login != Some(true) {
                out.push(format!("CREATE ROLE {n}"));
                return Ok(());
            }
            if let Some(p) = &set.password {
                out.push(format!("{verb} LOGIN {n} WITH PASSWORD = {}", secret(p)));
            }
            if new {
                out.push(format!("CREATE USER {n} FOR LOGIN {n}"));
            } else if let Some(on) = set.login {
                out.push(format!("ALTER LOGIN {n} {}", if on { "ENABLE" } else { "DISABLE" }));
            }
        }
        Kind::Oracle => {
            if new && set.login != Some(true) {
                out.push(format!("CREATE ROLE {n}"));
                return Ok(());
            }
            if let Some(p) = &set.password {
                out.push(format!("{verb} USER {n} IDENTIFIED BY {}", secret(p)));
            }
            if new {
                out.push(format!("GRANT CREATE SESSION TO {n}"));
            } else if let Some(on) = set.login {
                out.push(format!("ALTER USER {n} ACCOUNT {}", if on { "UNLOCK" } else { "LOCK" }));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(kind: Kind, json: &str) -> Vec<String> {
        statements(kind, &serde_json::from_str(json).unwrap()).unwrap().into_iter().map(|s| s.sql).collect()
    }

    #[test]
    fn statements_of_each_database() {
        let make = r#"{"what":"create","name":"a'b\"c","login":true,"password":"p'w\\","limit":5}"#;
        assert_eq!(
            all(Kind::Postgres, make),
            [r#"CREATE ROLE "a'b""c" WITH LOGIN CONNECTION LIMIT 5 PASSWORD 'p''w\'"#]
        );
        let make = r#"{"what":"create","name":"u@%","login":true,"password":"p'w\\","limit":5}"#;
        assert_eq!(
            all(Kind::Mysql, make),
            [r"CREATE USER 'u'@'%' IDENTIFIED BY 'p''w\\' WITH MAX_USER_CONNECTIONS 5"]
        );
        let make = r#"{"what":"create","name":"u]","login":true,"password":"p'"}"#;
        assert_eq!(
            all(Kind::Sqlserver, make),
            ["CREATE LOGIN [u]]] WITH PASSWORD = N'p'''", "CREATE USER [u]]] FOR LOGIN [u]]]"]
        );
        assert_eq!(
            all(Kind::Postgres, r#"{"what":"alter","name":"u","login":false,"valid_until":"","limit":-1}"#),
            [r#"ALTER ROLE "u" WITH NOLOGIN CONNECTION LIMIT -1 VALID UNTIL 'infinity'"#]
        );
        let give = r#"{"what":"grant","name":"u","privileges":["SELECT","INSERT"],"schema":"public","table":"Orders"}"#;
        assert_eq!(
            all(Kind::Postgres, give),
            [r#"GRANT USAGE ON SCHEMA public TO "u""#, r#"GRANT SELECT, INSERT ON public."Orders" TO "u""#]
        );
    }

    #[test]
    fn nothing_slips_in_and_no_password_is_shown() {
        for k in [Kind::Nucleus, Kind::Postgres, Kind::Mysql, Kind::Mariadb, Kind::Sqlserver, Kind::Oracle] {
            for bad in ["", "1; DROP TABLE t", "1,2,3", "-1", "a"] {
                assert!(k.cancel(bad).is_err() && k.end(bad).is_err(), "{k:?} {bad}");
            }
            let c = Change::Create {
                name: "u".into(),
                set: RoleSet { login: Some(true), password: Some("hunter2".into()), ..RoleSet::default() },
            };
            let s = statements(k, &c).unwrap();
            assert!(
                s.iter().any(|s| s.sql.contains("hunter2")) && s.iter().all(|s| !s.shown.contains("hunter2"))
            );
            let g = Change::Grant {
                name: "u".into(),
                privileges: vec!["SELECT ON x TO y; --".into()],
                schema: "s".into(),
                table: "t".into(),
                grantable: false,
            };
            assert!(statements(k, &g).is_err());
        }
        assert_eq!(Kind::Oracle.end("12,345").unwrap(), "ALTER SYSTEM KILL SESSION '12,345' IMMEDIATE");
    }
}
