# Making a release

For the maintainers.  A release is made by GitHub from a tag
([`release.yml`](../.github/workflows/release.yml)); nothing is built or
signed on anyone's own computer.

## Steps

1. The version, the same in `Cargo.toml` and `app/pubspec.yaml` (there with a
   build number after `+`, one more each time), and `cargo check` for
   `Cargo.lock`.
2. In `CHANGELOG.md`, *Unreleased* becomes `## x.y.z — date`: the release's
   notes are taken from there.
3. Pushed to `main`, and CI green: without that the release stops.
4. `git tag vx.y.z && git push origin vx.y.z`.

The workflow started by hand (*Actions › release › Run workflow*) builds the
packages, installs them and starts the app, and publishes nothing.

A job that failed can be run again alone.  A version that is out is never
changed: what is wrong with it is put right by the next one.

## What is made

| Package | |
|---|---|
| `…-macos-universal.dmg`, `.tar.gz` | Apple's chips and Intel's in one |
| `…-windows-x86_64.msi`, `.zip` | the installer is for the user alone, no administrator needed |
| `…_amd64.deb`, `….x86_64.rpm`, `…-linux-x86_64.tar.gz` | built on Ubuntu 22.04; needs GTK 3 |
| `workbench-cli-…` | for each system, the command line alone ([command-line.md](command-line.md)) |
| `install.sh`, `install.ps1` | fetch the right one, check it, install it |
| `SHA256SUMS` | of all of them |
| `update.json` | what the app reads to learn of a newer version |

`packaging/package.sh` makes them for the system it runs on, and
`packaging/try.sh` installs and starts them.

They go to GitHub's release, and from there to the download server,
`https://download.workbench.nucleusdb.org` (DigitalOcean Spaces):
`releases/v…/`, never changed; `latest/`, where the packages are by a name
without the version as well, for the website's links
(`latest/nucleus-workbench-windows-x86_64.msi`); and the two scripts at the top.
The app and the scripts ask it first, and GitHub if it does not answer.

Last, the website is told: it then shows the new version and this version's
documentation (`docs/guide.md`, `databases.md`, `ai-agents.md` and the
changelog, from the tag).  Without `WEB_DISPATCH_TOKEN` it finds them on its
own daily run.

## How the app trusts an update

`update.json` holds a text and its Ed25519 signature.  The text names the
version and each system's package, with its size and SHA-256.  The app has the
public key built in (`crates/wb-core/src/update.pub`), and takes nothing that
is not signed with its other half: neither from the download server nor from
GitHub.  What was changed, is older, or is for another system is refused.

**The private key cannot be replaced.**  An app that is installed knows only
this one.  If it is lost, those apps stay as they are and have to be
installed anew by hand; if it is stolen, a release with a new public key has
to go out at once, and people have to be told.

## Secrets

In the GitHub environment `release`, which only tags `v*` may use.  Names
only; the values are nowhere else in the repository or its logs.

| Name | |
|---|---|
| `UPDATE_KEY` | the private key above, PEM; a copy is with the maintainer |
| `SPACES_KEY`, `SPACES_SECRET` | a key of the workbench's own storage alone |
| `SPACES_BUCKET`, `SPACES_REGION`, `SPACES_URL` | variables, not secret |

Outside that environment, a secret of the repository: `WEB_DISPATCH_TOKEN`, a
fine-grained token of `davidsarosi92/nucleus-web` alone, *Actions: write*.  It
starts the website's workflow and cannot push.

## Before a release for production

GitHub never shows a secret again, so it is no copy of one.  Before the
first release that is not a preview, and once a year after it:

- [ ] The private key of the updates is kept in two places outside GitHub,
      one of them not on the computer in daily use, and the maintainer
      knows where.
- [ ] That copy was tried: with OpenSSL 3 its public half is what the app has
      built in.

      ```sh
      openssl pkey -in <the copy> -pubout -outform DER | tail -c 32 | xxd -p -c 64
      cat crates/wb-core/src/update.pub
      ```

- [ ] An installed app of the version before was updated to a new one.
- [ ] No secret's value lies in a plain file on a computer: neither the key
      nor the storage's.
- [ ] The storage's key reaches that storage alone, and the download server's
      certificate is valid.

## Not signed by Apple or Microsoft

The packages carry no Developer ID and no Authenticode signature yet, so
macOS and Windows warn at the first start of what a browser downloaded
(README tells what to do).  What `install.sh` fetches is not marked as
downloaded by a browser, and starts without that.
