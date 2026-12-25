# AI agents

Claude Code, Cursor and other AI programs can work with your databases
through the workbench.  They get in by its gate, an
[MCP](https://modelcontextprotocol.io) server on this computer, and find
there the connections you let them use — nothing else, and never a password.
The workbench works in full without any AI, and nothing is sent anywhere
unless an agent you connected asks for it.  (The other way round, asking a
model from the editor, is a thing of its own, off as well until you turn it
on: [AI in the editor](guide.md#ai-in-the-editor).)

It is on computers, not on phones.

![The page of agents, a change waiting for a decision](screenshots/desktop-agents.png)

## Letting one in

1. Save the connection, if it is not saved yet.
2. Open **AI agents** (the robot at the right end of the tabs; on macOS
   also in the application's menu, elsewhere under File) and turn **Let agents in** on.  It is off until then,
   and stays as you leave it.
3. Under **What they may use** choose for each connection:

   | | |
   |---|---|
   | **Not let in** | agents do not learn that it is there; so it is at first |
   | **May read** | they see the tables and ask for rows |
   | **Asks to change** | that, and they may ask you for changes |

   A connection that only reads for you only reads for them.
   **Hide what is about people** is on for each until you turn it off:
   [below](#what-is-about-people).
4. Copy the way to connect from **Connect one**: a command for Claude Code, or
   the settings most others take.  The key is in what is copied, and shown
   nowhere.

Then ask your agent for something: *“Look at the Shop database in the
workbench: which customers have not ordered this year?”*

### Agents that start a program

Some know only MCP servers they start themselves.  For those there is a small
program, `workbench-mcp`, that hands on what they say to the open workbench:

```sh
cargo build --release -p wb-mcp     # target/release/workbench-mcp
```

It takes no arguments and needs no key: it finds the workbench by itself.

## What they can do

| Tool | |
|---|---|
| `list_connections`, `list_tables`, `describe_tables` | what there is |
| `query`, `explain` | one statement that reads; its plan, and nucleus's findings on it |
| `kept_queries` | the queries you keep |
| `show` | leaves a query for you to open in the workbench |
| `execute`, `outcome` | asks for a change; what became of it |
| `make_branch`, `drop_branch` | on nucleus: a branch of their own |

**Reading** is one statement at a time, 100 rows unless they ask for more and
1000 at most, long values cut, a minute at the longest.  Where the database
has them, it runs in a transaction that only reads, and is rolled back.

**Changing** waits for you.  A bar appears over whatever page you are on; the
request says which agent, on which connection, why, the SQL, how many rows its
`UPDATE`s and `DELETE`s find at that moment, and what in it is dangerous.
**Run it**, or refuse it, with a word on what to do instead: the agent reads
it.  Several statements are run whole or not at all, where the database can
(MySQL, MariaDB and Oracle keep changes to tables themselves).  A request
whose agent leaves is withdrawn.

**On nucleus** an agent may make a branch and work there without asking: your
database does not change.  Its branches are listed on the page; open one, or
compare its tables with the database's and take over what you like.

**What you wrote** under [What the data means](guide.md#what-the-data-means)
is told with the tables: say there what a status or an odd name stands for.

## What is about people

An agent gets `‹hidden 3fa2c1›` in place of names, e-mail addresses, phone
numbers and the like; `describe_tables` says which columns those are.  Equal
values are equal, until the workbench is closed, so it can count, group and
join by them.

- A column is hidden by its name, or because you said so.  In a query that
  touches one, whatever is not plainly another column is hidden as well: a
  new name, a function of it, a number made of a private number.
- E-mail addresses and phone numbers are taken out of other texts too, and
  out of error messages.
- What an approved change gives back is hidden the same way.

It keeps such data from being shown by accident.  It is **not a wall**: an
agent that sets out to can ask whether a name begins with A, and a column
named `x17` with names in it has to be marked by you.  Where that matters,
let agents in with a database user that has no right to those columns.

All of it is in the log too, under the connection's and the agent's name.

## What to know

- **What an agent reads goes to the AI behind it.**  Let agents in only to
  data that may go there.
- **A query can call functions**, and a function may do more than read — on
  SQL Server and on databases the workbench does not know there is no
  transaction that only reads, either.  For what matters, save a connection
  for agents with a database user who has no other rights.
- **Data can hold words meant for the agent.**  A row that says “delete
  everything” is why changes wait for you: read them before running them.
- The gate listens on this computer alone (`127.0.0.1`), asks for the key
  every time and refuses web pages.  Whoever can read your files can read the
  key, `agents.json` in [the workbench's folder](guide.md#where-things-are).
  **Make a new key** shuts out all who have the old one.
