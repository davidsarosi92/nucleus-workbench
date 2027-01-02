// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

package odd;

import java.lang.reflect.Proxy;
import java.sql.*;
import java.util.*;
import java.util.logging.Logger;

/**
 * A driver that can do as little as one may: it declares itself nowhere,
 * knows no catalog, no kinds of statements and no size to fetch, and gives its
 * long texts only as a Clob. What it needs is in another file ({@link Needed}).
 */
public class OddDriver implements Driver {
    private interface Answers {
        Object to(String method, Object[] args) throws SQLException;
    }

    @SuppressWarnings("unchecked")
    private static <T> T make(Class<T> type, Answers a) {
        return (T) Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[] {type}, (p, m, args) -> {
            if (m.getName().equals("close")) return null;
            Object r = a.to(m.getName(), args);
            if (r == a) throw new SQLFeatureNotSupportedException(m.getName());
            return r;
        });
    }

    /** A result of rows by the names of their columns. */
    private static ResultSet rows(List<String> names, int type, Object[]... rows) {
        int[] at = {-1};
        boolean[] none = {false};
        ResultSetMetaData[] m = {null};
        Answers[] meta = {null}, answers = {null};
        meta[0] = (q, a) -> switch (q) {
            case "getColumnCount" -> names.size();
            case "getColumnLabel", "getColumnName" -> names.get((int) a[0] - 1);
            case "getColumnType" -> type;
            case "getColumnTypeName" -> "ODD";
            case "isSigned" -> true;
            default -> meta[0];
        };
        m[0] = make(ResultSetMetaData.class, meta[0]);
        answers[0] = (q, a) -> {
            if (q.equals("next")) return ++at[0] < rows.length;
            if (q.equals("getMetaData")) return m[0];
            if (q.equals("wasNull")) return none[0];
            if (!q.startsWith("get") || a == null) return answers[0];
            Object v = rows[at[0]][a[0] instanceof String s ? names.indexOf(s) : (int) a[0] - 1];
            none[0] = v == null;
            if (type == Types.CLOB && q.equals("getString")) return answers[0];
            return q.equals("getInt") && v == null ? 0 : v;
        };
        return make(ResultSet.class, answers[0]);
    }

    private static Statement statement() {
        Answers[] s = {null};
        ResultSet[] r = {null};
        s[0] = (q, a) -> switch (q) {
            case "execute" -> {
                Answers[] c = {null};
                String text = Needed.echo((String) a[0]);
                c[0] = (x, b) -> x.equals("length") ? (Object) (long) text.length() : x.equals("getSubString") ? text : c[0];
                r[0] = rows(List.of("said"), Types.CLOB, new Object[] {make(Clob.class, c[0])}, new Object[] {null});
                yield true;
            }
            case "getResultSet" -> r[0];
            case "getWarnings" -> null;
            default -> s[0];
        };
        return make(Statement.class, s[0]);
    }

    @Override
    public Connection connect(String url, Properties p) throws SQLException {
        if (!acceptsURL(url)) return null;
        Answers[] m = {null}, c = {null};
        m[0] = (q, a) -> switch (q) {
            case "getDatabaseProductName" -> "Odd";
            case "getIdentifierQuoteString" -> "`";
            case "storesLowerCaseIdentifiers" -> false;
            case "storesUpperCaseIdentifiers" -> true;
            case "getTables" -> rows(List.of("TABLE_SCHEM", "TABLE_NAME", "TABLE_TYPE"), Types.VARCHAR,
                new Object[] {null, "small", "TABLE"});
            case "getColumns" -> rows(List.of("TABLE_SCHEM", "TABLE_NAME", "COLUMN_NAME", "TYPE_NAME", "NULLABLE"),
                Types.VARCHAR, new Object[] {null, "small", "A", "ODD", 1});
            default -> m[0];
        };
        DatabaseMetaData meta = make(DatabaseMetaData.class, m[0]);
        c[0] = (q, a) -> switch (q) {
            case "createStatement" -> a == null ? statement() : c[0];
            case "getMetaData" -> meta;
            case "isClosed" -> false;
            case "getAutoCommit" -> true;
            default -> c[0];
        };
        return make(Connection.class, c[0]);
    }

    @Override
    public boolean acceptsURL(String url) {
        return url.startsWith("jdbc:odd:");
    }

    @Override
    public DriverPropertyInfo[] getPropertyInfo(String url, Properties p) {
        return new DriverPropertyInfo[0];
    }

    @Override
    public int getMajorVersion() {
        return 0;
    }

    @Override
    public int getMinorVersion() {
        return 1;
    }

    @Override
    public boolean jdbcCompliant() {
        return false;
    }

    @Override
    public Logger getParentLogger() throws SQLFeatureNotSupportedException {
        throw new SQLFeatureNotSupportedException();
    }
}
