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

## Before a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd app
dart format -l 120 --set-exit-if-changed lib hook integration_test test_driver
flutter analyze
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
