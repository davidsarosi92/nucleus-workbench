// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

package wb;

import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.sql.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.UnaryOperator;
import java.util.jar.*;

/**
 * Runs a vendor's JDBC driver in a process of its own, one connection each:
 * requests on standard input, frames on standard output (kind, length,
 * body). A batch is sent when it is asked for, so a slow reader holds the
 * database back and not this process's memory.
 */
public final class Host {
    /** A batch ends at this many bytes though it has fewer rows. */
    private static final int BATCH_BYTES = 4 << 20;

    private static final int TEXT = 0, BOOL = 1, INT = 2, LONG = 3, FLOAT = 4, DOUBLE = 5, BYTES = 6;

    private final DataInputStream in;
    private final DataOutputStream out;
    private final BlockingQueue<Object[]> work = new LinkedBlockingQueue<>();
    private final BlockingQueue<Character> steps = new LinkedBlockingQueue<>();

    private Connection connection;
    private int fetch;
    /** The driver streams only outside autocommit (PostgreSQL's). */
    private boolean readsInTransaction;
    private boolean inBlock, failed;
    private String session = "", kill = "";
    private Callable<Connection> another;
    private boolean left;
    private boolean fixedSchema, ownSchemaOnly;
    private final Set<String> system = new HashSet<>();

    /** What a cancel is for: never a later statement. */
    private final Object running = new Object();
    private Statement statement;
    private long number = -1;
    private long cancelled = -1;

    private Host(InputStream in, OutputStream out) {
        this.in = new DataInputStream(new BufferedInputStream(in));
        this.out = new DataOutputStream(new BufferedOutputStream(out, 1 << 16));
    }

    public static void main(String[] args) throws Exception {
        if (args.length > 0 && args[0].equals("--inspect")) {
            inspect(args);
            return;
        }
        PrintStream out = System.out;
        System.setOut(System.err); // a driver that prints must not break the frames
        new Host(System.in, out).serve();
    }

    /** The driver classes the jars declare, and their title and version; runs none of their code. */
    private static void inspect(String[] args) throws IOException {
        PrintStream out = new PrintStream(System.out, true, "UTF-8");
        boolean declared = false;
        for (int i = 1; i < args.length; i++) {
            try (JarFile jar = new JarFile(args[i])) {
                JarEntry e = jar.getJarEntry("META-INF/services/java.sql.Driver");
                if (e == null) continue;
                declared = true;
                out.println("declares\t" + i);
                BufferedReader r = new BufferedReader(
                    new InputStreamReader(jar.getInputStream(e), StandardCharsets.UTF_8));
                for (String line; (line = r.readLine()) != null; ) {
                    line = line.replaceFirst("#.*", "").trim();
                    if (!line.isEmpty()) out.println("class\t" + line);
                }
                Manifest m = jar.getManifest();
                if (m == null) continue;
                Attributes a = m.getMainAttributes();
                String[][] names = {
                    {"title", "Implementation-Title", "Bundle-Name", "Specification-Title"},
                    {"version", "Implementation-Version", "Bundle-Version"},
                };
                for (String[] n : names) {
                    for (int k = 1; k < n.length; k++) {
                        String v = a.getValue(n[k]);
                        if (v != null && !v.isBlank()) {
                            out.println(n[0] + "\t" + v.replaceAll("\\s+", " ").trim());
                            break;
                        }
                    }
                }
            }
        }
        if (!declared) undeclared(args, out);
    }

    /** Old drivers declare nothing: the classes that are one, loaded but never begun. */
    private static void undeclared(String[] args, PrintStream out) throws IOException {
        URL[] urls = new URL[args.length - 1];
        for (int i = 1; i < args.length; i++) urls[i - 1] = new File(args[i]).toURI().toURL();
        ClassLoader loader = new URLClassLoader(urls, ClassLoader.getPlatformClassLoader());
        for (int i = 1; i < args.length; i++) {
            boolean found = false;
            try (JarFile jar = new JarFile(args[i])) {
                for (JarEntry e : Collections.list(jar.entries())) {
                    String name = e.getName();
                    if (!name.endsWith("Driver.class") || name.startsWith("META-INF/")) continue;
                    name = name.substring(0, name.length() - 6).replace('/', '.');
                    try {
                        Class<?> c = Class.forName(name, false, loader);
                        int m = c.getModifiers();
                        if (!Driver.class.isAssignableFrom(c) || java.lang.reflect.Modifier.isAbstract(m)
                            || !java.lang.reflect.Modifier.isPublic(m)) continue;
                        c.getConstructor();
                        out.println("class\t" + name);
                        found = true;
                    } catch (ReflectiveOperationException | LinkageError x) {
                        // not one that could be used
                    }
                }
            }
            if (found) out.println("declares\t" + i);
        }
    }

    // ------------------------------------------------------------- requests

    private String text() throws IOException {
        byte[] b = new byte[in.readInt()];
        in.readFully(b);
        return new String(b, StandardCharsets.UTF_8);
    }

    /** Reads requests; the work is another thread's, so a cancel is heard while it goes on. */
    private void serve() throws Exception {
        Thread worker = new Thread(this::work, "work");
        worker.setDaemon(true);
        worker.start();
        for (;;) {
            int op = in.read();
            switch (op) {
                case -1, 'B' -> { // the workbench leaves, or is gone: so is its connection
                    leaveFor(worker);
                    return;
                }
                case 'C' -> {
                    String[] jars = new String[in.readInt()];
                    for (int i = 0; i < jars.length; i++) jars[i] = text();
                    String name = text(), url = text();
                    fetch = in.readInt();
                    readsInTransaction = in.readBoolean();
                    Properties p = new Properties();
                    for (int n = in.readInt(); n > 0; n--) p.setProperty(text(), text());
                    session = text();
                    kill = text();
                    fixedSchema = in.readBoolean();
                    ownSchemaOnly = in.readBoolean();
                    for (int n = in.readInt(); n > 0; n--) system.add(text().toUpperCase(Locale.ROOT));
                    work.add(new Object[] {'C', jars, name, url, p});
                }
                case 'Q' -> work.add(new Object[] {'Q', in.readLong(), text()});
                case 'T' -> work.add(new Object[] {'T'});
                case 'W' -> work.add(new Object[] {'W'});
                case 'S' -> work.add(new Object[] {'S', text()});
                case 'F', 'X' -> steps.add((char) op);
                case 'K' -> {
                    long n = in.readLong();
                    Statement s = null;
                    synchronized (running) {
                        cancelled = Math.max(cancelled, n);
                        if (number == n) s = statement;
                    }
                    if (s != null) {
                        try {
                            s.cancel();
                        } catch (Throwable t) {
                            System.err.println("cancel: " + t);
                        }
                        insist(s, n);
                    }
                }
                default -> throw new IOException("request " + op);
            }
        }
    }

    /**
     * Cancels again while the same statement still runs: a driver drops the
     * one that comes just before it has begun.
     */
    private void insist(Statement s, long n) {
        Thread again = new Thread(() -> {
            for (long pause = 250; ; pause = Math.min(pause * 2, 4000)) {
                try {
                    Thread.sleep(pause);
                    synchronized (running) {
                        if (number != n || statement != s) return;
                    }
                    s.cancel();
                } catch (InterruptedException e) {
                    return;
                } catch (Throwable t) {
                    System.err.println("cancel: " + t);
                }
            }
        }, "insist");
        again.setDaemon(true);
        again.start();
    }

    /** Stops what runs, closes the connection and ends: soon, whatever the driver does. */
    private void leaveFor(Thread worker) throws InterruptedException {
        work.clear();
        work.add(new Object[] {'B'});
        steps.add('X');
        Thread stop = new Thread(() -> {
            Statement s;
            synchronized (running) {
                cancelled = Long.MAX_VALUE;
                s = statement;
            }
            try {
                if (s != null) s.cancel();
            } catch (Throwable t) {
                System.err.println("cancel: " + t);
            }
        });
        stop.setDaemon(true);
        stop.start();
        worker.join(1200);
        Runtime.getRuntime().halt(0);
    }

    /** What is not committed is not wanted: a driver may commit it when closed (Oracle's). */
    private void bye() {
        if (connection == null) return;
        try {
            if (!connection.getAutoCommit()) connection.rollback();
        } catch (Throwable t) {
            System.err.println("rolling back: " + t);
        }
        try {
            connection.close();
        } catch (Throwable t) {
            System.err.println("closing: " + t);
        }
    }

    private void work() {
        try {
            for (;;) {
                Object[] w = work.take();
                if ((char) w[0] == 'B') {
                    bye();
                    return;
                }
                try {
                    switch ((char) w[0]) {
                        case 'C' -> connect((String[]) w[1], (String) w[2], (String) w[3], (Properties) w[4]);
                        case 'S' -> {
                            // MySQL's databases are what others call schemas.
                            if (schemas().isEmpty()) connection.setCatalog((String) w[1]);
                            else connection.setSchema((String) w[1]);
                            done("", 0);
                        }
                        case 'Q' -> run((long) w[1], (String) w[2]);
                        case 'W' -> said();
                        default -> catalog();
                    }
                } catch (IOException e) {
                    throw e;
                } catch (Throwable t) { // a driver's errors, NoClassDefFound and OutOfMemory too
                    if (inBlock && readsInTransaction) failed = true;
                    fail(t);
                }
            }
        } catch (Throwable t) {
            System.err.println(t);
            System.exit(1);
        }
    }

    private void connect(String[] jars, String name, String url, Properties p) throws Exception {
        URL[] urls = new URL[jars.length];
        for (int i = 0; i < jars.length; i++) urls[i] = new File(jars[i]).toURI().toURL();
        ClassLoader loader = new URLClassLoader(urls, ClassLoader.getPlatformClassLoader());
        Thread.currentThread().setContextClassLoader(loader);
        Driver d = (Driver) Class.forName(name, true, loader).getDeclaredConstructor().newInstance();
        connection = d.connect(url, p);
        if (connection == null) {
            // One maker's files may hold several drivers, each for its own addresses.
            Iterator<Driver> others = ServiceLoader.load(Driver.class, loader).iterator();
            while (connection == null) {
                Driver other;
                try {
                    if (!others.hasNext()) break;
                    other = others.next();
                } catch (ServiceConfigurationError e) {
                    continue;
                }
                if (other.getClass() == d.getClass() || other.getClass().getClassLoader() != loader) continue;
                connection = other.connect(url, p);
                d = other;
            }
        }
        if (connection == null) {
            throw new SQLException("The driver does not take this address: " + url.replaceFirst("[?;].*", ""));
        }
        Driver its = d;
        another = () -> its.connect(url, p);
        if (!session.isEmpty()) {
            try (Statement s = connection.createStatement(); ResultSet r = s.executeQuery(session)) {
                r.next();
                kill += Long.parseLong(r.getString(1));
            }
        }
        DatabaseMetaData m = connection.getMetaData();
        Frame f = new Frame();
        f.text(or("", m::getDatabaseProductName) + " " + or("", m::getDatabaseProductVersion));
        // How it writes names, for a database without a profile.
        f.text(or("", m::getIdentifierQuoteString));
        f.write(or(false, m::storesLowerCaseIdentifiers) ? 1
            : or(false, m::storesUpperCaseIdentifiers) ? 2
            : or(false, m::storesMixedCaseIdentifiers) || or(false, m::supportsMixedCaseIdentifiers) ? 3 : 0);
        f.send('W');
    }

    private interface Told<T> {
        T ask() throws SQLException;
    }

    /** What the driver tells, or `other` where it cannot. */
    private static <T> T or(T other, Told<T> q) {
        try {
            T t = q.ask();
            return t == null ? other : t;
        } catch (SQLException | RuntimeException | LinkageError e) {
            return other;
        }
    }

    /** Some drivers have only the plain kind. */
    private Statement statement() throws SQLException {
        try {
            return connection.createStatement(ResultSet.TYPE_FORWARD_ONLY, ResultSet.CONCUR_READ_ONLY);
        } catch (SQLFeatureNotSupportedException | UnsupportedOperationException | AbstractMethodError e) {
            return connection.createStatement();
        }
    }

    private static String firstWord(String sql) {
        String s = sql.replaceFirst("^(\\s+|--[^\\n]*(\\n|$)|/\\*(?s:.*?)\\*/|\\()+", "");
        int n = 0;
        while (n < s.length() && Character.isLetter(s.charAt(n))) n++;
        return s.substring(0, n).toUpperCase(Locale.ROOT);
    }

    /**
     * Ends on the server a statement whose rows are not wanted any more: a
     * driver that streams reads them all when the result is closed.
     */
    private void leave() {
        if (session.isEmpty()) return;
        left = true;
        try (Connection c = another.call(); Statement s = c.createStatement()) {
            s.execute(kill);
        } catch (Throwable t) { // then it is slow, not wrong
            System.err.println("leaving: " + t);
        }
    }

    private void run(long n, String sql) throws Exception {
        String word = firstWord(sql);
        // The driver's own way with transactions: it keeps count of them.
        boolean savepoint = sql.toUpperCase(Locale.ROOT).matches("(?s).*\\bTO\\b.*");
        // BEGIN opens a transaction only alone or by its full name: else it
        // is a block of statements (Oracle, SQL Server).
        boolean alone = sql.strip().matches(
            "(?is)(BEGIN|COMMIT|END|ROLLBACK|START\\s+TRANSACTION)(\\s+(TRAN|TRANSACTION|WORK|ISOLATION|READ)\\b[^;]*)?\\s*;?");
        if (alone && (word.equals("BEGIN") || word.equals("START")) && !inBlock) {
            connection.setAutoCommit(false);
            inBlock = true;
            done("BEGIN", 0);
            return;
        }
        if (inBlock && alone && (word.equals("COMMIT") || word.equals("END") || word.equals("ROLLBACK") && !savepoint)) {
            boolean commit = !word.equals("ROLLBACK") && !failed;
            try {
                if (commit) connection.commit();
                else connection.rollback();
            } finally {
                inBlock = failed = false;
                connection.setAutoCommit(true);
            }
            done(commit ? "COMMIT" : "ROLLBACK", 0);
            return;
        }
        boolean reads = Set.of("SELECT", "WITH", "VALUES", "TABLE", "SHOW").contains(word);
        boolean own = !inBlock && reads && readsInTransaction;
        if (own) connection.setAutoCommit(false);
        boolean good = false;
        try (Statement s = statement()) {
            if (reads) {
                try {
                    s.setFetchSize(fetch);
                } catch (SQLFeatureNotSupportedException | UnsupportedOperationException | AbstractMethodError e) {
                    // then as many at once as it likes
                }
            }
            synchronized (running) {
                statement = s;
                number = n;
                if (cancelled >= n) throw new SQLException("cancelled", "57014");
            }
            long count;
            try {
                // A block may count changes before it gives rows: the first
                // rows are its result.
                boolean gives = s.execute(sql);
                count = 0;
                for (int i = 0; !gives && i < 1000; i++) {
                    int changed = s.getUpdateCount();
                    if (changed < 0) break;
                    count += changed;
                    gives = s.getMoreResults();
                }
                if (gives) {
                    ResultSet r = s.getResultSet();
                    left = false;
                    try {
                        count = rows(r);
                    } finally {
                        try {
                            r.close();
                        } catch (SQLException e) {
                            if (!left) throw e; // that it was ended is no news
                        }
                    }
                }
            } finally {
                keep(s);
                synchronized (running) {
                    statement = null;
                    number = -1;
                }
            }
            if (left) {
                // Should the end have come late, it meets this one.
                left = false;
                try (Statement t = connection.createStatement()) {
                    t.execute("SELECT 1");
                } catch (SQLException e) {
                    System.err.println("after leaving: " + e);
                }
            }
            good = true;
            if (own) {
                connection.commit();
                own = false;
                connection.setAutoCommit(true);
            }
            done(word, count);
        } finally {
            if (own) {
                if (!good) connection.rollback();
                connection.setAutoCommit(true);
            }
        }
    }

    /** What the database said beside its results, until it is asked for. */
    private final List<String> said = new ArrayList<>();
    private long saidLetters;

    private void keep(Statement s) {
        try {
            for (SQLWarning w = s.getWarnings(); w != null; w = w.getNextWarning()) {
                String m = w.getMessage();
                if (m == null || said.size() >= 10_000 || saidLetters + m.length() > 8 << 20) continue;
                said.add(m);
                saidLetters += m.length();
            }
        } catch (Throwable t) { // beside the result: it is not worth losing that for
        }
    }

    private void said() throws IOException {
        Frame f = new Frame();
        f.number(said.size());
        for (String s : said) f.text(s);
        said.clear();
        saidLetters = 0;
        f.send('W');
    }

    // -------------------------------------------------------------- results

    private static int layout(ResultSetMetaData m, int c) throws SQLException {
        return switch (m.getColumnType(c)) {
            case Types.BOOLEAN -> BOOL;
            // A truth value in most databases, a string of bits in PostgreSQL's `bit`.
            case Types.BIT -> m.getColumnTypeName(c).toLowerCase(Locale.ROOT).startsWith("bool")
                || m.getPrecision(c) == 1 ? BOOL : TEXT;
            case Types.TINYINT, Types.SMALLINT -> INT;
            case Types.INTEGER -> m.isSigned(c) ? INT : LONG;
            case Types.BIGINT -> m.isSigned(c) ? LONG : TEXT;
            case Types.REAL -> FLOAT;
            case Types.FLOAT, Types.DOUBLE -> DOUBLE;
            case Types.BINARY, Types.VARBINARY, Types.LONGVARBINARY, Types.BLOB -> BYTES;
            // Decimals exact, dates and times as the database writes them.
            default -> TEXT;
        };
    }

    private static boolean numeric(int type) {
        return switch (type) {
            case Types.TINYINT, Types.SMALLINT, Types.INTEGER, Types.BIGINT, Types.REAL, Types.FLOAT,
                Types.DOUBLE, Types.NUMERIC, Types.DECIMAL -> true;
            default -> false;
        };
    }

    private long rows(ResultSet r) throws Exception {
        ResultSetMetaData m = r.getMetaData();
        int n = m.getColumnCount();
        int[] layout = new int[n];
        Frame head = new Frame();
        head.number(n);
        for (int c = 0; c < n; c++) {
            layout[c] = layout(m, c + 1);
            head.text(m.getColumnLabel(c + 1));
            head.text(m.getColumnTypeName(c + 1));
            head.write(layout[c]);
            head.write(numeric(m.getColumnType(c + 1)) ? 1 : 0);
        }
        steps.clear();
        head.send('H');
        Column[] columns = new Column[n];
        for (int c = 0; c < n; c++) columns[c] = new Column(layout[c]);
        long total = 0;
        boolean more = true;
        while (more) {
            int rows = 0, bytes = 0;
            while (rows < 16384 && bytes < BATCH_BYTES && (more = r.next())) {
                for (int c = 0; c < n; c++) bytes += columns[c].add(r, c + 1, rows);
                rows++;
            }
            total += rows;
            if (steps.take() == 'X') {
                if (more) leave();
                return total;
            }
            if (rows == 0) break;
            Frame b = new Frame();
            b.number(rows);
            for (Column c : columns) c.write(b, rows);
            b.send('B');
        }
        return total;
    }

    /** A column of a batch: a bit a row (set for a value), then the values, little-endian. */
    private static final class Column {
        final int layout;
        final int width;
        byte[] valid = new byte[2048];
        ByteBuffer data = ByteBuffer.allocate(1 << 14).order(ByteOrder.LITTLE_ENDIAN);
        ByteBuffer offsets = ByteBuffer.allocate(4 * 16385).order(ByteOrder.LITTLE_ENDIAN);

        Column(int layout) {
            this.layout = layout;
            width = switch (layout) {
                case BOOL -> 1;
                case INT, FLOAT -> 4;
                case LONG, DOUBLE -> 8;
                default -> 0;
            };
            offsets.putInt(0);
        }

        int add(ResultSet r, int c, int row) throws SQLException {
            byte[] bytes = null;
            room(8);
            switch (layout) {
                case BOOL -> data.put((byte) (r.getBoolean(c) ? 1 : 0));
                case INT -> data.putInt(r.getInt(c));
                case LONG -> data.putLong(r.getLong(c));
                case FLOAT -> data.putFloat(r.getFloat(c));
                case DOUBLE -> data.putDouble(r.getDouble(c));
                case BYTES -> bytes = bytes(r, c);
                default -> {
                    String s = string(r, c);
                    if (s != null) bytes = s.getBytes(StandardCharsets.UTF_8);
                }
            }
            if (!(width == 0 ? bytes == null : r.wasNull())) valid[row >> 3] |= (byte) (1 << (row & 7));
            if (width > 0) return width;
            if (bytes != null) {
                room(bytes.length);
                data.put(bytes);
            }
            offsets.putInt(data.position());
            return bytes == null ? 4 : bytes.length + 4;
        }

        /** Large values are read another way by some drivers. */
        private static byte[] bytes(ResultSet r, int c) throws SQLException {
            try {
                return r.getBytes(c);
            } catch (SQLException | UnsupportedOperationException e) {
                try {
                    Blob b = r.getBlob(c);
                    return b == null ? null : b.getBytes(1, (int) Math.min(b.length(), 1 << 29));
                } catch (SQLException | RuntimeException | LinkageError x) {
                    throw e;
                }
            }
        }

        private static String string(ResultSet r, int c) throws SQLException {
            try {
                return r.getString(c);
            } catch (SQLException | UnsupportedOperationException e) {
                try {
                    Object o = r.getObject(c);
                    return o == null ? null
                        : o instanceof Clob t ? t.getSubString(1, (int) Math.min(t.length(), 1 << 29))
                        : o instanceof java.sql.Array a ? Arrays.deepToString(new Object[] {a.getArray()})
                        : o.toString();
                } catch (SQLException | RuntimeException | LinkageError x) {
                    throw e;
                }
            }
        }

        private void room(int n) {
            if (data.remaining() >= n) return;
            int size = Math.max(Math.addExact(data.position(), n), Math.min(data.capacity() * 2, 1 << 30));
            data = ByteBuffer.allocate(size).order(ByteOrder.LITTLE_ENDIAN).put(data.flip());
        }

        void write(Frame f, int rows) {
            f.write(valid, 0, (rows + 7) / 8);
            Arrays.fill(valid, (byte) 0);
            if (width == 0) {
                f.write(offsets.array(), 0, offsets.position());
                offsets.clear();
                offsets.putInt(0);
            }
            f.write(data.array(), 0, data.position());
            data.clear();
        }
    }

    // -------------------------------------------------------------- catalog

    private List<String> schemas() throws SQLException {
        List<String> out = new ArrayList<>();
        try (ResultSet r = connection.getMetaData().getSchemas()) {
            while (r.next()) out.add(r.getString("TABLE_SCHEM"));
        }
        return out;
    }

    private boolean hidden(String schema) {
        return schema == null || schema.startsWith("pg_") || schema.equalsIgnoreCase("information_schema")
            || system.contains(schema.toUpperCase(Locale.ROOT));
    }

    private interface Question {
        void ask() throws SQLException;
    }

    /**
     * Asked again when it fails: another session may have dropped a table
     * just then.  In a transaction that a failure would end, only back to
     * where it was.
     */
    private void asked(Question q) throws SQLException {
        for (int left = 5;; left--) {
            Savepoint before = inBlock && readsInTransaction && !failed ? connection.setSavepoint() : null;
            try {
                q.ask();
                if (before != null) connection.releaseSavepoint(before);
                return;
            } catch (SQLException e) {
                if (connection.isClosed()) throw e;
                if (before != null) connection.rollback(before);
                if (left == 0 || failed || e instanceof SQLFeatureNotSupportedException) throw e;
            }
            try {
                Thread.sleep(5L << (5 - left));
            } catch (InterruptedException e) {
                throw new SQLException(e);
            }
        }
    }

    /** What a driver cannot tell is left out, not the end of all the rest. */
    private boolean told(Question q) throws SQLException {
        try {
            asked(q);
            return true;
        } catch (SQLException | RuntimeException | LinkageError e) {
            if (connection.isClosed()) throw e;
            return false;
        }
    }

    /** Whether the table is there still; yes, if that cannot be told. */
    private boolean there(DatabaseMetaData m, String catalog, String schema, String name) throws SQLException {
        boolean[] found = {false};
        return !told(() -> {
            found[0] = false;
            try (ResultSet r = m.getTables(catalog, schema, name, null)) {
                while (r.next()) found[0] |= name.equals(r.getString("TABLE_NAME"));
            }
        }) || found[0];
    }

    /** Drivers have words of their own for what can be read from. */
    private static boolean readable(String kind) {
        if (kind == null) return false;
        String k = kind.toUpperCase(Locale.ROOT);
        return (k.contains("TABLE") || k.contains("VIEW")) && !k.contains("SYSTEM") && !k.contains("TOAST")
            && !k.contains("TEMPORARY");
    }

    /** What it is: 0 a table, 1 a view, 2 one that keeps its rows. */
    private static int sort(String kind) {
        String k = kind.toUpperCase(Locale.ROOT);
        return !k.contains("VIEW") ? 0 : k.contains("MATERIALI") || k.contains("INDEXED") ? 2 : 1;
    }

    /** The columns of those tables, after what they have. */
    private void columns(DatabaseMetaData m, String catalog, String schema, String name,
        Map<List<String>, List<String[]>> tables) throws SQLException {
        Map<List<String>, List<String[]>> found = new HashMap<>();
        try (ResultSet r = m.getColumns(catalog, schema, name, "%")) {
            while (r.next()) {
                found.computeIfAbsent(Arrays.asList(r.getString("TABLE_SCHEM"), r.getString("TABLE_NAME")),
                    k -> new ArrayList<>()).add(new String[] {
                        r.getString("COLUMN_NAME"),
                        r.getString("TYPE_NAME"),
                        r.getInt("NULLABLE") == DatabaseMetaData.columnNoNulls ? "" : "1",
                    });
            }
        }
        found.forEach((k, v) -> tables.computeIfPresent(k, (x, had) -> had.isEmpty() ? v : had));
    }

    private void catalog() throws Exception {
        DatabaseMetaData m = connection.getMetaData();
        // An old driver may know of neither.
        String here = or(null, connection::getCatalog), home = or(null, connection::getSchema);
        List<String> schemas = new ArrayList<>();
        told(() -> schemas.addAll(schemas()));
        boolean databases = schemas.isEmpty();
        if (databases) {
            told(() -> {
                try (ResultSet r = m.getCatalogs()) {
                    while (r.next()) schemas.add(r.getString(1));
                }
            });
        }
        schemas.removeIf(this::hidden);
        String only = ownSchemaOnly ? home : null;
        Map<List<String>, List<String[]>> tables = new LinkedHashMap<>();
        Map<List<String>, Integer> sorts = new HashMap<>();
        asked(() -> {
            tables.clear();
            try (ResultSet r = m.getTables(here, only, "%", null)) {
                while (r.next()) {
                    if (!readable(r.getString("TABLE_TYPE"))) continue;
                    if (r.getString("TABLE_SCHEM") != null && hidden(r.getString("TABLE_SCHEM"))) continue;
                    List<String> k = Arrays.asList(r.getString("TABLE_SCHEM"), r.getString("TABLE_NAME"));
                    tables.put(k, new ArrayList<>());
                    sorts.put(k, sort(r.getString("TABLE_TYPE")));
                }
            }
        });
        boolean columns = told(() -> columns(m, here, only, "%", tables));
        // Listed, but gone before their columns were asked for; or made
        // again since.
        List<List<String>> bare = new ArrayList<>();
        if (columns) tables.forEach((k, v) -> {
            if (v.isEmpty()) bare.add(k);
        });
        for (List<String> k : bare.subList(0, Math.min(bare.size(), 100))) {
            String schema = k.get(0), name = k.get(1);
            boolean told = true;
            // It can go and come again between any two questions. One that
            // is there each time has no columns.
            for (int i = 0; told && tables.containsKey(k) && tables.get(k).isEmpty() && i < 6; i++) {
                if (i > 1) Thread.sleep(2L << i);
                if (!there(m, here, schema, name)) tables.remove(k);
                else told = told(() -> columns(m, here, schema, name, tables));
            }
            if (!told) break;
            if (tables.containsKey(k) && tables.get(k).isEmpty() && !there(m, here, schema, name)) tables.remove(k);
        }
        Frame f = new Frame();
        Frame keys = new Frame();
        int[] foreign = {0};
        int asked = 0;
        // How many tables one after another it could not tell this of.
        int noPrimary = 0, noForeign = 0;
        String current = databases ? here : home;
        String own = home;
        // Empty for the one names are looked up in.
        UnaryOperator<String> of = s -> s == null || s.equals(databases ? here : own) ? "" : s;
        if (fixedSchema) schemas.clear();
        f.text(current);
        f.number(schemas.size());
        for (String s : schemas) f.text(s);
        Frame all = new Frame();
        int count = 0;
        for (var t : tables.entrySet()) {
            String schema = t.getKey().get(0), name = t.getKey().get(1);
            Set<String> primary = new HashSet<>();
            // A question a table: not for thousands of them.
            if (asked++ < 500) {
                boolean p = noPrimary < 3 && told(() -> {
                    primary.clear();
                    try (ResultSet r = m.getPrimaryKeys(here, schema, name)) {
                        while (r.next()) primary.add(r.getString("COLUMN_NAME"));
                    }
                });
                boolean k = noForeign < 3 && told(() -> {
                    Frame its = new Frame();
                    int n = 0;
                    try (ResultSet r = m.getImportedKeys(here, schema, name)) {
                        while (r.next()) {
                            its.number(r.getInt("KEY_SEQ"));
                            its.text(of.apply(schema));
                            its.text(name);
                            its.text(r.getString("FKCOLUMN_NAME"));
                            its.text(of.apply(r.getString(databases ? "PKTABLE_CAT" : "PKTABLE_SCHEM")));
                            its.text(r.getString("PKTABLE_NAME"));
                            its.text(r.getString("PKCOLUMN_NAME"));
                            n++;
                        }
                    }
                    keys.writeBytes(its.toByteArray());
                    foreign[0] += n;
                });
                // The driver cannot tell, or this one table is gone: then
                // the others are still asked about.
                if ((noPrimary < 3 && !p || noForeign < 3 && !k) && !there(m, here, schema, name)) continue;
                noPrimary = p ? 0 : noPrimary + 1;
                noForeign = k ? 0 : noForeign + 1;
            }
            count++;
            all.text(of.apply(schema));
            all.text(name);
            all.write(sorts.getOrDefault(t.getKey(), 0));
            all.number(t.getValue().size());
            for (String[] c : t.getValue()) {
                all.text(c[0]);
                all.text(c[1]);
                all.write(c[2].isEmpty() ? 0 : 1);
                all.write(primary.contains(c[0]) ? 1 : 0);
            }
        }
        f.number(count);
        all.writeTo(f);
        f.number(foreign[0]);
        keys.writeTo(f);
        f.send('T');
    }

    // --------------------------------------------------------------- frames

    private void done(String command, long count) throws IOException {
        Frame f = new Frame();
        f.text(command);
        f.number((int) (count >>> 32));
        f.number((int) count);
        f.write(txn());
        f.send('D');
    }

    private int txn() {
        return !inBlock ? 0 : failed ? 2 : 1;
    }

    private void fail(Throwable t) throws IOException {
        String code = "", message = t.getMessage();
        boolean lost = connection == null;
        if (t instanceof SQLException e) {
            code = e.getSQLState() == null ? "" : e.getSQLState();
            lost |= code.startsWith("08");
        } else {
            message = t.getClass().getSimpleName() + (message == null ? "" : ": " + message);
        }
        for (Throwable c = t; c != null; c = c.getCause() == c ? null : c.getCause()) {
            if (c instanceof UnsupportedClassVersionError) {
                message = "This driver needs a newer Java than " + Runtime.version().feature()
                    + ": download Java in the settings, under Drivers. " + c.getMessage();
                break;
            }
            if (c instanceof NoClassDefFoundError || c instanceof ClassNotFoundException) {
                message = "The driver needs more than the files it was added with: " + c.getMessage().replace('/', '.')
                    + " is in none of them. Add it again together with the .jar files it needs, or look for it in"
                    + " Maven Central, which names them.";
                break;
            }
        }
        if (!lost) {
            try {
                lost = connection.isClosed();
            } catch (Throwable x) {
                lost = true;
            }
        }
        Frame f = new Frame();
        f.text(code);
        f.text(message == null ? t.toString() : message);
        f.write(lost ? 1 : 0);
        f.write(txn());
        f.send('E');
    }

    private final class Frame extends ByteArrayOutputStream {
        void number(int n) {
            write(n >>> 24);
            write(n >>> 16);
            write(n >>> 8);
            write(n);
        }

        void text(String s) {
            byte[] b = (s == null ? "" : s).getBytes(StandardCharsets.UTF_8);
            number(b.length);
            write(b, 0, b.length);
        }

        void send(char kind) throws IOException {
            out.writeByte(kind);
            out.writeInt(count);
            out.write(buf, 0, count);
            out.flush();
        }
    }
}
