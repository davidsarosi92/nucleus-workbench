# Security policy

## Reporting a vulnerability

Please report security problems **privately**, not in a public issue,
pull request or discussion:

- On GitHub, open the repository's **Security** tab and choose
  **Report a vulnerability** (GitHub's private vulnerability reporting).
  Only the maintainers see the report.

Include what you can: the version or commit, how to reproduce it (a
statement, a server's answer, a file), what an attacker gains,
and whether it is already known elsewhere.

What happens next:

- The report is acknowledged within **7 days**, with a first assessment
  (whether it is a vulnerability, how severe) within **14 days**.
- The fix is developed in a private security advisory; you are asked
  to check it, and credited in the advisory unless you prefer not to be.
- The advisory is published with the release that fixes it — a CVE is
  requested where one applies — and the release notes name it.  The aim
  is a fix within 90 days of the report; if it takes longer, you are
  told why and when.

Please give us that time before disclosing a problem publicly.

## Supported versions

The newest release.  A fix comes as a new version, which the app offers by
itself; older ones are not mended.

## Scope

In scope: how passwords are kept (the operating system's keychain) and
anything that could reveal them, in the log, a file or an error; the
checks of servers' certificates and of SSH servers' keys; what a server, a result or a file opened
could make the app do beyond showing it; statements run that the user did
not ask for; files left readable by others, temporary ones and exports
among them; the gate for AI agents: getting in without its key or from a
web page, a connection reached that was not let, a change run that was not
approved; the AI asked from the editor: its key sent anywhere but to the
address it was given for, or anything sent that the app does not say; an
update taken that was not signed with the project's key; a
statement that changes something run by a notebook or an alert, or a page saved
of one that runs a script; and the store of drivers, which must not load a file that was
changed after it was added, nor download one, or Java, that is not the one named.

Out of scope: what an agent does with what it was let to read; what a driver the user added does by itself — it is its
maker's program and runs with the user's rights, as the app says when one
is added; a backup or an export read by someone who may read the folder it
was saved in — they are plain text by design; and what needs control of
the user's account on the computer already.

Problems of the database or its client belong to
[nucleus's own policy](https://github.com/davidsarosi92/nucleus/security/policy).
