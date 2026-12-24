# Contributing to nucleus-workbench

Thank you for wanting to help.  Repository content (code, comments,
documents, commit messages) is in English.  What goes wrong in the
database itself, or in its client, belongs to
[nucleus](https://github.com/davidsarosi92/nucleus/issues).

## Licence of contributions: the CLA

nucleus-workbench is one copyright holder's work (see
[AUTHORS](AUTHORS)), under the GNU AGPL version 3 only.  So that it stays
one holder's work — which is what lets the holder publish it in app
stores, offer other licences, a commercial one among them, or pass the
whole of it on — a contribution is accepted only once its authors have
signed the [Contributor Licence Agreement](CLA.md).  In short:

- **You grant a licence; you keep your copyright.**  The holder may use,
  change and distribute your contribution and license it to others under
  any terms — open-source, commercial or proprietary — and the same for
  any patent of yours it practises.
- **It is yours to give.**  You wrote it, or may submit it; if your
  employer has rights in what you write, they agreed (an organisation
  can sign for its people: the CLA's Part B).  What in it came from
  elsewhere is marked, with its licence.
- **Everyone receives it** under AGPL-3.0-only; you are named in AUTHORS.
- **No warranty**, and no duty to support it.
- **The holder may change the CLA and transfer it** — to a buyer of
  nucleus-workbench, for example — and decides which version new
  contributions are taken under; what you contributed before stays under
  the version you signed.

You sign once, for all your contributions: on your first pull request a
check (`cla`) asks you to comment

    I sign the nucleus-workbench CLA, version 1.0

and records it (`scripts/cla.py`; the signatures are public, on the
`cla-signatures` branch); a new version is asked for the same way.
nucleus's own CLA is another agreement: having signed that one is not
enough here.  The CLA's text is what counts; this list only sums it up.

## Where code comes from

Ideas from elsewhere are written in this project's own code, and
credited.  Code from elsewhere is agreed on first, and comes only under a
licence that goes with AGPL-3.0 (MIT, BSD, Apache-2.0, zlib, ISC), with
its copyright line and licence kept.  A new code file starts with its
SPDX header, as those beside it do, with your name added to the copyright
line if you want it there.

## Words

The app speaks English, German, Spanish, French, Italian and Hungarian.  A
text a user sees is written in English as `tr('…')`, with `{0}`, `{1}` where
values go; whole sentences, never parts put together.  Its translations are
in `app/assets/words`, and `python3 tools/words.py missing` lists those that
lack one.  Better words are welcome from anyone who works in the language.
A new language is a file there and a line in `app/lib/words.dart`.

## The interface

What comes again looks and acts the same everywhere, so that a user learns
it once.  It is in `app/lib/ui.dart`, and `python3 tools/ui.py` says where
something else is used.  There may be several kinds of a thing, when each
has its reason: these are the kinds.

**Buttons**

| | |
|---|---|
| `MainButton` | what the dialog or page is for: one, filled, at the right end |
| `cancelButton` | the way back that changes nothing: always **Cancel**, always first |
| `OtherButton` | another way to go on, between the two |
| `closeButton` | the only one where something is just told: **Close** |
| outlined | side by side choices of the same weight, on a page |

- A whole page has them in a `PageBar` at its bottom, where a dialog has them.
  A canvas that is worked on, as the designer, has them in the bar at its top.
- Red (`loses: true`) is what loses data or work that cannot be had back,
  and nothing else is red.
- `…` at the end: something is asked before anything happens.
- A button says what it does, not *OK* or *Yes*.  **Drop** is for what is in
  the database, **Remove** for what the app keeps in its own lists,
  **Discard** for work not saved, **Apply** carries out what was looked over.

**Messages**

| | |
|---|---|
| under the field (`errorText`) | what is wrong with that field |
| `Wrong` | why a page or form cannot show or do what it is for; stays there |
| beside the main button (`PageBar.wrong`) | why it cannot be pressed yet |
| `say` | something was done, or a hint: gone by itself in a moment |
| `fail` | an action did not succeed: red, stays longer, can be closed; when long, a dialog it can be copied from |
| `showTold` | a result too long for a moment |
| a dialog that asks | before something is lost, or done to the database |

- An error says what is wrong and, where it is known, what to do.
- What the user typed is still there after an error.

**The rest**

- `Nothing`: a page with nothing in it says so, and how it gets something;
  `Nothing.yet` while it is being asked.
- `Hint`: small words that explain the field above.
- `SqlView`: SQL to look at, in the editor's colours.
- Fields look as the theme has them; code is in `codeFont`.
- The same thing has the same icon: a bin drops or removes, a cross closes or
  takes off a list, a plus adds, the round arrow reads again.

## Before a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd app
dart format -l 120 --set-exit-if-changed lib hook integration_test test_driver
flutter analyze
python3 ../tools/words.py check
python3 ../tools/ui.py
flutter test integration_test/app_test.dart -d macos    # or linux, windows
```

- What a database can do is asked of its driver and its profile, never
  guessed from its name.
- Nothing waits on the UI's thread, and what takes long can be stopped.
- A new page or dialog goes into `app/integration_test/fits_test.dart`:
  it has to fit in every size of window.
- Tests against servers run where their addresses are set: see
  `.github/workflows/ci.yml`.

## Security

Report vulnerabilities privately — see [SECURITY.md](SECURITY.md).
